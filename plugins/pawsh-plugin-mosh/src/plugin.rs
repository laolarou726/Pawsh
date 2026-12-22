//! Zero-UI domain plugin (`MoshPlugin`) and shared runtime state (`MoshSharedState`) for
//! `"pawsh.mosh"`.

use crate::argv::{MoshEnvironmentStatus, detect_mosh_environment};
use crate::model::{MoshPluginConfig, MoshProfile};
use crate::prediction::PredictionMetrics;
use crate::quick_connect::MoshQuickConnectProvider;
use crate::transport::MoshTransportProvider;
use crate::{CMD_CONNECT, CMD_SETTINGS, PLUGIN_ID};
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

/// Capability bits declared by both [`MoshPlugin`] and [`crate::MoshUiPlugin`].
pub const fn mosh_capabilities() -> PluginCapabilities {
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
        .union(PluginCapabilities::NETWORK_IO)
}

/// Thread-safe state shared between [`MoshPlugin`], [`MoshTransportProvider`], and
/// [`crate::MoshUiPlugin`].
#[derive(Debug, Default)]
pub struct MoshSharedState {
    pub active: bool,
    pub config: MoshPluginConfig,
    pub environment: MoshEnvironmentStatus,
    pub environment_probed: bool,
    pub session_telemetry: HashMap<SessionId, PredictionMetrics>,
    pub revision: u64,
}

impl MoshSharedState {
    pub fn apply_config(&mut self, config: MoshPluginConfig) {
        self.config = config;
        self.bump_revision();
    }

    pub fn refresh_environment(&mut self) {
        self.environment = detect_mosh_environment(&self.config.mosh_binary);
        self.environment_probed = true;
        self.bump_revision();
    }

    pub fn ensure_environment_probed(&mut self) {
        if !self.environment_probed {
            self.refresh_environment();
        }
    }

    pub fn upsert_profile(&mut self, profile: MoshProfile) {
        if let Some(existing) = self.config.profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            self.config.profiles.push(profile);
        }
        self.bump_revision();
    }

    pub fn delete_profile(&mut self, id: &str) -> bool {
        let before = self.config.profiles.len();
        self.config.profiles.retain(|p| p.id != id);
        if self.config.profiles.len() == before {
            false
        } else {
            self.bump_revision();
            true
        }
    }

    pub fn toggle_favorite(&mut self, id: &str) -> bool {
        if let Some(p) = self.config.profiles.iter_mut().find(|p| p.id == id) {
            p.favorite = !p.favorite;
            self.bump_revision();
            true
        } else {
            false
        }
    }

    pub fn clear_ephemeral(&mut self) {
        self.session_telemetry.clear();
        self.environment_probed = false;
        self.bump_revision();
    }

    #[inline]
    pub fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
}

/// Zero-UI domain plugin implementing [`PawshPlugin`] for `"pawsh.mosh"`.
pub struct MoshPlugin {
    shared: Arc<RwLock<MoshSharedState>>,
}

impl MoshPlugin {
    pub fn new(shared: Arc<RwLock<MoshSharedState>>) -> Self {
        Self { shared }
    }

    pub fn shared_state(&self) -> &Arc<RwLock<MoshSharedState>> {
        &self.shared
    }
}

impl PawshPlugin for MoshPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "Mosh Roaming Transport",
            version: env!("CARGO_PKG_VERSION"),
            description: "UDP roaming Mosh transport wrapper with Windows WSL fallback, saved profiles, and local predictive echo telemetry",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: mosh_capabilities(),
            optional_dependencies: &["pawsh.status_bar"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(crate::i18n::BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        let cfg = MoshPluginConfig::from_toml(ctx.raw_config());
        {
            let mut st = self.shared.write();
            st.apply_config(cfg);
            st.environment_probed = false;
            st.active = true;
        }

        ctx.register_transport(Arc::new(MoshTransportProvider::new(Arc::clone(
            &self.shared,
        ))))?;
        ctx.register_quick_connect(Arc::new(MoshQuickConnectProvider::new(Arc::clone(
            &self.shared,
        ))))?;

        ctx.register_command(
            CommandSpec::new(CMD_CONNECT, PLUGIN_ID, "Mosh Connect / Profiles")
                .with_description(
                    "Open the Mosh UDP roaming quick-connect and profile editor modal",
                )
                .with_category("Mosh")
                .with_icon(IconName::Wifi.asset_path())
                .with_keybinding(KeybindingSpec::new("cmd-alt-m", "ctrl-alt-m"))
                .with_shortcut_hints("⌘⌥M", "Ctrl+Alt+M"),
        )?;

        ctx.register_command(
            CommandSpec::new(CMD_SETTINGS, PLUGIN_ID, "Mosh Transport Settings")
                .with_description(
                    "Open Mosh binary detection, WSL fallback, and predictive echo preferences",
                )
                .with_category("Mosh")
                .with_icon(IconName::Sliders.asset_path()),
        )?;

        ctx.subscribe_hooks(
            HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_SYSTEM_POWER_NET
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
        let parsed = MoshPluginConfig::from_toml(Some(config));
        let mut st = self.shared.write();
        let binary_changed = st.config.mosh_binary != parsed.mosh_binary;
        st.apply_config(parsed);
        if binary_changed {
            st.environment_probed = false;
        }
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionClosed { session_id } => {
                if self
                    .shared
                    .write()
                    .session_telemetry
                    .remove(session_id)
                    .is_some()
                {
                    vec![HostAction::NotifyPluginUi]
                } else {
                    Vec::new()
                }
            }
            HostEvent::SystemWake => {
                let mut st = self.shared.write();
                if st.session_telemetry.is_empty() {
                    return Vec::new();
                }
                for metrics in st.session_telemetry.values_mut() {
                    if metrics.roaming_state == crate::prediction::RoamingState::Connected {
                        metrics.roaming_state = crate::prediction::RoamingState::Reconnecting;
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::NetworkChanged { online } => {
                let mut st = self.shared.write();
                if st.session_telemetry.is_empty() {
                    return Vec::new();
                }
                let next_state = if *online {
                    crate::prediction::RoamingState::Reconnecting
                } else {
                    crate::prediction::RoamingState::Roaming
                };
                for metrics in st.session_telemetry.values_mut() {
                    metrics.roaming_state = next_state;
                }
                vec![HostAction::NotifyPluginUi]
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
    use crate::SCHEME_MOSH;
    use pawsh_plugin_api::{CommandId, PluginHost, PluginsConfig};
    use std::path::Path;

    #[test]
    fn mosh_plugin_activates_registers_transport_and_cleans_up_on_deactivate() {
        let shared = Arc::new(RwLock::new(MoshSharedState::default()));
        let mut host = PluginHost::new();
        let id = host
            .register(Box::new(MoshPlugin::new(Arc::clone(&shared))))
            .unwrap();

        assert!(host.transport_provider(SCHEME_MOSH).is_none());

        host.activate_plugin(&id, &PluginsConfig::default(), Path::new("."))
            .unwrap();
        assert!(host.is_active(&id));
        assert!(!shared.read().environment_probed);
        assert!(host.transport_provider(SCHEME_MOSH).is_some());
        assert_eq!(host.quick_connect_providers().len(), 1);
        assert!(host.commands().get(&CommandId::from(CMD_CONNECT)).is_some());
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_SETTINGS))
                .is_some()
        );

        host.deactivate_plugin(&id).unwrap();
        assert!(host.transport_provider(SCHEME_MOSH).is_none());
        assert!(host.quick_connect_providers().is_empty());
        assert!(host.commands().get(&CommandId::from(CMD_CONNECT)).is_none());
    }
}
