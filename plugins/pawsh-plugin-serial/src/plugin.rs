//! Zero-UI domain plugin (`SerialPlugin`) and shared state (`SerialSharedState`) for `pawsh.serial`.

use crate::config::{DiscoveredSerialPort, SerialPluginConfig, SerialProfile};
use crate::quick_connect::SerialQuickConnectProvider;
use crate::sys::discover_serial_ports;
use crate::transport::{SerialPluginEvent, SerialSessionStatus, SerialTransportProvider};
use crate::xymodem::{SerialTransferOutcome, SerialTransferProgress};
use crate::{
    CMD_CANCEL_TRANSFER, CMD_OPEN_PANEL, CMD_REFRESH_PORTS, CMD_TOGGLE_DTR, CMD_TOGGLE_HEX_MODE,
    CMD_TOGGLE_RTS, ICON_SERIAL_PATH, ICON_SERIAL_SVG, PLUGIN_ID,
};
use parking_lot::RwLock;
use pawsh_core::{PluginId, SessionId};
use pawsh_plugin_api::{
    CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult,
};
use std::collections::HashMap;
use std::sync::Arc;

/// Complete capability mask declared by both [`SerialPlugin`] and [`crate::SerialUiPlugin`].
pub const fn serial_capabilities() -> PluginCapabilities {
    PluginCapabilities::TRANSPORT
        .union(PluginCapabilities::QUICK_CONNECT)
        .union(PluginCapabilities::COMMANDS)
        .union(PluginCapabilities::STATUS_BAR_UI)
        .union(PluginCapabilities::TERMINAL_BAR_UI)
        .union(PluginCapabilities::OVERLAY_UI)
        .union(PluginCapabilities::SETTINGS_UI)
        .union(PluginCapabilities::SESSION_HOOKS)
        .union(PluginCapabilities::CONFIG_STORAGE)
        .union(PluginCapabilities::FILESYSTEM_READ)
}

/// Thread-safe state shared between [`SerialPlugin`] and [`crate::SerialUiPlugin`].
#[derive(Debug, Default)]
pub struct SerialSharedState {
    pub active: bool,
    pub config: SerialPluginConfig,
    pub discovered_ports: Vec<DiscoveredSerialPort>,
    pub ports_discovered: bool,
    pub live_sessions: HashMap<SessionId, SerialSessionStatus>,
    pub active_transfers: HashMap<SessionId, SerialTransferProgress>,
    pub last_transfer_outcomes: HashMap<SessionId, SerialTransferOutcome>,
}

impl SerialSharedState {
    pub fn apply_config(&mut self, cfg: SerialPluginConfig) {
        self.config = cfg;
    }

    pub fn refresh_ports(&mut self) {
        self.discovered_ports = discover_serial_ports();
        self.ports_discovered = true;
    }

    pub fn upsert_profile(&mut self, profile: SerialProfile) {
        if let Some(existing) = self.config.profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            self.config.profiles.push(profile);
        }
    }

    pub fn delete_profile(&mut self, id: &str) -> bool {
        let before = self.config.profiles.len();
        self.config.profiles.retain(|p| p.id != id);
        self.config.profiles.len() != before
    }

    pub fn clear_ephemeral(&mut self) {
        self.discovered_ports.clear();
        self.discovered_ports.shrink_to_fit();
        self.ports_discovered = false;
        self.live_sessions.clear();
        self.active_transfers.clear();
        self.last_transfer_outcomes.clear();
    }
}

/// Zero-UI lifecycle plugin implementing [`PawshPlugin`] for `"pawsh.serial"`.
pub struct SerialPlugin {
    shared: Arc<RwLock<SerialSharedState>>,
}

impl SerialPlugin {
    pub fn new(shared: Arc<RwLock<SerialSharedState>>) -> Self {
        Self { shared }
    }

    pub fn shared_state(&self) -> &Arc<RwLock<SerialSharedState>> {
        &self.shared
    }
}

impl PawshPlugin for SerialPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Serial Port",
            version: env!("CARGO_PKG_VERSION"),
            description: "Serial port terminal with hex view and DTR/RTS controls",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: serial_capabilities(),
            optional_dependencies: &["pawsh.status_bar"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(crate::i18n::BUNDLES);
        ctx.register_svg_asset(ICON_SERIAL_PATH, ICON_SERIAL_SVG);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = SerialPluginConfig::from_toml_value(ctx.raw_config());
        {
            let mut st = self.shared.write();
            st.apply_config(cfg);
            st.ports_discovered = false;
            st.active = true;
        }

        ctx.register_transport(Arc::new(SerialTransportProvider::new()))?;
        ctx.register_quick_connect(Arc::new(SerialQuickConnectProvider::new(Arc::clone(
            &self.shared,
        ))))?;

        ctx.register_command(
            CommandSpec::new(CMD_OPEN_PANEL, PLUGIN_ID, "Serial Port Connection")
                .with_description("Open the Serial Port connection & saved profiles panel")
                .with_category("Serial")
                .with_icon(ICON_SERIAL_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_TOGGLE_HEX_MODE,
                PLUGIN_ID,
                "Serial: Toggle Hex Display Mode",
            )
            .with_description("Toggle canonical Hex+ASCII display on the active serial session")
            .with_category("Serial")
            .with_icon(ICON_SERIAL_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_DTR, PLUGIN_ID, "Serial: Toggle DTR Signal")
                .with_description(
                    "Toggle the live Data Terminal Ready (DTR) line on the active serial session",
                )
                .with_category("Serial")
                .with_icon(ICON_SERIAL_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_TOGGLE_RTS, PLUGIN_ID, "Serial: Toggle RTS Signal")
                .with_description(
                    "Toggle the live Request To Send (RTS) line on the active serial session",
                )
                .with_category("Serial")
                .with_icon(ICON_SERIAL_PATH),
        )?;
        ctx.register_command(
            CommandSpec::new(CMD_REFRESH_PORTS, PLUGIN_ID, "Serial: Refresh Local Ports")
                .with_description("Rescan OS COM / tty serial ports")
                .with_category("Serial")
                .with_icon("icons/refresh-cw.svg"),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_CANCEL_TRANSFER,
                PLUGIN_ID,
                "Serial: Cancel Active File Transfer",
            )
            .with_description(
                "Abort active XMODEM, XMODEM-1K, or YMODEM transfer on the active serial session",
            )
            .with_category("Serial")
            .with_icon(ICON_SERIAL_PATH),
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
        let parsed = SerialPluginConfig::from_toml_value(Some(config));
        self.shared.write().apply_config(parsed);
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionTransportEvent(ev) => {
                if let Some(serial_ev) = SerialPluginEvent::from_plugin_event(ev) {
                    let mut st = self.shared.write();
                    if !st.active {
                        return Vec::new();
                    }
                    match serial_ev {
                        SerialPluginEvent::StatusUpdated(status) => {
                            st.live_sessions.insert(ev.session_id, status);
                        }
                        SerialPluginEvent::TransferProgress(prog) => {
                            st.active_transfers.insert(ev.session_id, prog);
                        }
                        SerialPluginEvent::TransferFinished(outcome) => {
                            st.active_transfers.remove(&ev.session_id);
                            st.last_transfer_outcomes.insert(ev.session_id, outcome);
                        }
                    }
                    return vec![HostAction::NotifyPluginUi];
                }
            }
            HostEvent::SessionClosed { session_id } => {
                let mut st = self.shared.write();
                let removed = st.live_sessions.remove(session_id).is_some()
                    | st.active_transfers.remove(session_id).is_some()
                    | st.last_transfer_outcomes.remove(session_id).is_some();
                if removed {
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
    fn plugin_activates_registers_transport_quick_connect_commands_and_purges_on_deactivate() {
        let mut host = PluginHost::new();
        let (domain, _ui) = crate::create_plugin_pair();
        let shared = Arc::clone(domain.shared_state());
        let id = host.register(Box::new(domain)).unwrap();

        let cfg = PluginsConfig::default();
        host.activate_plugin(&id, &cfg, &PathBuf::from("/tmp"))
            .unwrap();

        assert!(host.is_active(&id));
        assert!(!shared.read().ports_discovered);
        assert!(host.transport_provider("serial").is_some());
        assert_eq!(host.quick_connect_providers().len(), 1);
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_PANEL))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_HEX_MODE))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_DTR))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_TOGGLE_RTS))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_CANCEL_TRANSFER))
                .is_some()
        );
        assert_eq!(
            host.i18n().t("serial.panel.title"),
            "Serial Port Connection"
        );

        host.deactivate_plugin(&id).unwrap();
        assert!(!host.is_active(&id));
        assert!(host.transport_provider("serial").is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert_eq!(host.commands().all(), []);
        assert!(host.hook_mask().is_empty());
    }
}
