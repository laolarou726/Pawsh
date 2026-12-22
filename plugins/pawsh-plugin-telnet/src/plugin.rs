//! Zero-UI domain plugin (`TelnetPlugin`) and shared state (`TelnetSharedState`) for `pawsh.telnet`.

use crate::config::{TelnetPluginConfig, TelnetProfile};
use crate::quick_connect::TelnetQuickConnectProvider;
use crate::transport::{
    RawTcpTransportProvider, TelnetPluginEvent, TelnetSessionStatus, TelnetTransportProvider,
};
use crate::{
    CMD_CONNECT, CMD_CONNECT_RAW_TCP, CMD_TOGGLE_HEX_MODE, CMD_TOGGLE_LOCAL_ECHO, ICON_TELNET_PATH,
    ICON_TELNET_SVG, PLUGIN_ID,
};
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionId};
use pawsh_plugin_api::{
    CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult,
};
use pawsh_ui::IconName;
use std::collections::HashMap;
use std::sync::Arc;

/// Complete capability mask declared by both [`TelnetPlugin`] and [`crate::TelnetUiPlugin`].
pub const fn telnet_capabilities() -> PluginCapabilities {
    PluginCapabilities::TRANSPORT
        .union(PluginCapabilities::QUICK_CONNECT)
        .union(PluginCapabilities::COMMANDS)
        .union(PluginCapabilities::STATUS_BAR_UI)
        .union(PluginCapabilities::TERMINAL_BAR_UI)
        .union(PluginCapabilities::OVERLAY_UI)
        .union(PluginCapabilities::SETTINGS_UI)
        .union(PluginCapabilities::SESSION_HOOKS)
        .union(PluginCapabilities::CONFIG_STORAGE)
        .union(PluginCapabilities::NETWORK_IO)
}

/// Thread-safe state shared between [`TelnetPlugin`] and [`crate::TelnetUiPlugin`].
#[derive(Debug, Default)]
pub struct TelnetSharedState {
    pub active: bool,
    pub config: TelnetPluginConfig,
    pub live_sessions: HashMap<SessionId, TelnetSessionStatus>,
}

impl TelnetSharedState {
    pub fn apply_config(&mut self, cfg: TelnetPluginConfig) {
        self.config = cfg;
    }

    pub fn upsert_host(&mut self, host: TelnetProfile) {
        if let Some(existing) = self.config.hosts.iter_mut().find(|h| h.id == host.id) {
            *existing = host;
        } else {
            self.config.hosts.push(host);
        }
    }

    pub fn delete_host(&mut self, id: &str) -> bool {
        let before = self.config.hosts.len();
        self.config.hosts.retain(|h| h.id != id);
        self.config.hosts.len() != before
    }

    pub fn clear_ephemeral(&mut self) {
        self.live_sessions.clear();
    }
}

/// Zero-UI lifecycle plugin implementing [`PawshPlugin`] for `"pawsh.telnet"`.
pub struct TelnetPlugin {
    shared: Arc<RwLock<TelnetSharedState>>,
}

impl TelnetPlugin {
    pub fn new(shared: Arc<RwLock<TelnetSharedState>>) -> Self {
        Self { shared }
    }

    pub fn shared_state(&self) -> &Arc<RwLock<TelnetSharedState>> {
        &self.shared
    }
}

impl PawshPlugin for TelnetPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Telnet & Raw TCP",
            version: env!("CARGO_PKG_VERSION"),
            description: "Pure-Rust RFC 854 Telnet (IAC/NAWS/TTYPE/SGA/ECHO/BINARY) and Raw TCP byte-stream transport with Hex debugging",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: telnet_capabilities(),
            optional_dependencies: &["pawsh.status_bar"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(crate::i18n::BUNDLES);
        ctx.register_svg_asset(ICON_TELNET_PATH, ICON_TELNET_SVG);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = TelnetPluginConfig::from_toml_value(ctx.raw_config());
        {
            let mut st = self.shared.write();
            st.apply_config(cfg);
            st.active = true;
        }

        // Register BOTH `"telnet"` (RFC 854) and `"tcp"` (Raw TCP) transport schemes.
        ctx.register_transport(Arc::new(TelnetTransportProvider::new()))?;
        ctx.register_transport(Arc::new(RawTcpTransportProvider::new()))?;
        ctx.register_quick_connect(Arc::new(TelnetQuickConnectProvider::new(Arc::clone(
            &self.shared,
        ))))?;

        ctx.register_command(
            CommandSpec::new(CMD_CONNECT, PLUGIN_ID, "Telnet: New Connection")
                .with_description("Open the RFC 854 Telnet & saved hosts connection dialog")
                .with_category("Telnet")
                .with_icon(IconName::MonitorTerminal.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_CONNECT_RAW_TCP, PLUGIN_ID, "Raw TCP: New Connection")
                .with_description(
                    "Open a raw bidirectional TCP socket debugger session (Redis, SMTP, HTTP, custom)",
                )
                .with_category("Telnet")
                .with_icon(IconName::Plug.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_LOCAL_ECHO,
                PLUGIN_ID,
                "Telnet / TCP: Cycle Local Echo",
            )
            .with_description(
                "Cycle Local Echo mode (Auto / On / Off) on the active Telnet or Raw TCP session",
            )
            .with_category("Telnet")
            .with_icon(IconName::MonitorTerminal.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_HEX_MODE,
                PLUGIN_ID,
                "Telnet / TCP: Toggle Hex Display Mode",
            )
            .with_description(
                "Toggle canonical Hex+ASCII display on the active Telnet or Raw TCP session",
            )
            .with_category("Telnet")
            .with_icon(IconName::MonitorTerminal.asset_path()),
        )?;

        ctx.subscribe_hooks(
            HookFlags::ON_TRANSPORT_INTERACTION
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_LOCALE_CHANGED,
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
        let parsed = TelnetPluginConfig::from_toml_value(Some(config));
        self.shared.write().apply_config(parsed);
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionTransportEvent(ev) => {
                if let Some(TelnetPluginEvent::StatusUpdated(status)) =
                    TelnetPluginEvent::from_plugin_event(ev)
                {
                    self.shared
                        .write()
                        .live_sessions
                        .insert(ev.session_id, status);
                    return vec![HostAction::NotifyPluginUi];
                }
            }
            HostEvent::SessionClosed { session_id } => {
                if self
                    .shared
                    .write()
                    .live_sessions
                    .remove(session_id)
                    .is_some()
                {
                    return vec![HostAction::NotifyPluginUi];
                }
            }
            HostEvent::LocaleChanged(_) => {
                return vec![HostAction::NotifyPluginUi];
            }
            _ => {}
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_plugin_api::{CommandId, PluginHost, PluginsConfig};
    use std::path::PathBuf;

    #[test]
    fn plugin_registers_both_telnet_and_tcp_schemes_and_purges_cleanly() {
        let mut host = PluginHost::new();
        let (domain, _ui) = crate::create_plugin();
        let id = host.register(domain).unwrap();

        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();

        assert!(host.is_active(&id));
        assert!(host.transport_provider("telnet").is_some());
        assert!(host.transport_provider("tcp").is_some());
        assert_eq!(host.quick_connect_providers().len(), 1);
        assert!(host.commands().get(&CommandId::from(CMD_CONNECT)).is_some());
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CONNECT_RAW_TCP))
                .is_some()
        );
        assert_eq!(
            host.i18n().t("telnet.dialog.title"),
            "Telnet & Raw TCP Connection"
        );

        host.deactivate_plugin(&id).unwrap();
        assert!(!host.is_active(&id));
        assert!(host.transport_provider("telnet").is_none());
        assert!(host.transport_provider("tcp").is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert_eq!(host.commands().all(), []);
        assert!(host.hook_mask().is_empty());
    }
}
