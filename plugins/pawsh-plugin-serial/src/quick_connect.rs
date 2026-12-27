//! [`QuickConnectProvider`] exposing saved serial profiles, OS-discovered serial ports,
//! and direct `serial://` / `COM*` / `/dev/tty*` parsing to `pawsh.command_palette`.

use crate::config::{
    SERIAL_TRANSPORT_ID, SerialProfile, is_unix_serial_path, is_windows_com_name, parse_serial_uri,
};
use crate::i18n::SerialKey;
use crate::plugin::SerialSharedState;
use crate::{
    CMD_CONFIGURE_PORT_PREFIX, CMD_DELETE_PROFILE_PREFIX, CMD_EDIT_PROFILE_PREFIX, CMD_OPEN_PANEL,
    CMD_REFRESH_PORTS, ICON_SERIAL_PATH,
};
use parking_lot::RwLock;
use pawsh_plugin_api::{
    CommandId, ConnectionCreateAction, ConnectionProviderMeta, QuickConnectEntry,
    QuickConnectProvider,
};
use std::sync::Arc;

/// Zero-coupling Quick Connect provider for `pawsh.serial`.
pub struct SerialQuickConnectProvider {
    shared: Arc<RwLock<SerialSharedState>>,
}

impl SerialQuickConnectProvider {
    pub fn new(shared: Arc<RwLock<SerialSharedState>>) -> Self {
        Self { shared }
    }
}

impl QuickConnectProvider for SerialQuickConnectProvider {
    fn provider_id(&self) -> &'static str {
        SERIAL_TRANSPORT_ID
    }

    fn provider_meta(&self) -> ConnectionProviderMeta {
        ConnectionProviderMeta {
            provider_id: SERIAL_TRANSPORT_ID.to_string(),
            display_name: SerialKey::SidebarSectionTitle.key().to_string(),
            short_name: SerialKey::SidebarShortName.key().to_string(),
            icon_path: Some(ICON_SERIAL_PATH.to_string()),
            transport_schemes: vec![SERIAL_TRANSPORT_ID.to_string()],
            primary_create_command: Some(CommandId::new(CMD_OPEN_PANEL)),
            refresh_command: Some(CommandId::new(CMD_REFRESH_PORTS)),
            priority: 30,
            show_when_empty_in_filter: true,
        }
    }

    fn create_actions(&self) -> Vec<ConnectionCreateAction> {
        vec![ConnectionCreateAction {
            id: CMD_OPEN_PANEL.to_string(),
            label: SerialKey::MenuNewSerial.key().to_string(),
            description: Some(SerialKey::MenuNewSerialDesc.key().to_string()),
            icon_path: Some(ICON_SERIAL_PATH.to_string()),
            command_id: CommandId::new(CMD_OPEN_PANEL),
            shortcut_hint: None,
            priority: 30,
        }]
    }

    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
        let trimmed = query.trim();
        if trimmed.is_empty() || trimmed.starts_with('>') {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        let looks_serial = lower.starts_with("serial://")
            || is_windows_com_name(trimmed.split(['@', '?']).next().unwrap_or(""))
            || is_unix_serial_path(trimmed.split(['@', '?']).next().unwrap_or(""));
        if !looks_serial {
            return None;
        }

        let profile = parse_serial_uri(trimmed).ok()?;
        let subtitle = profile.display_subtitle();
        let target = profile.to_session_target();
        let i18n = pawsh_core::global_i18n().snapshot();
        Some(QuickConnectEntry {
            id: format!("serial:direct:{}:{}", profile.port, profile.baud_rate),
            provider_id: SERIAL_TRANSPORT_ID.to_string(),
            title: i18n.fmt(SerialKey::qc_connect_to(&profile.port)),
            subtitle,
            badge: Some(i18n.msg(SerialKey::QcBadgeDirect).into_owned()),
            icon_path: Some(ICON_SERIAL_PATH.to_string()),
            color_tag: None,
            favorite: false,
            is_direct: true,
            target,
            edit_command: None,
            delete_command: None,
        })
    }

    fn search_entries(&self, query: &str) -> Vec<QuickConnectEntry> {
        let trimmed = query.trim();
        if trimmed.starts_with('>') {
            return Vec::new();
        }
        let q = trimmed.to_ascii_lowercase();

        let needs_discovery = {
            let state = self.shared.read();
            if !state.active {
                return Vec::new();
            }
            !state.ports_discovered && state.discovered_ports.is_empty()
        };
        if needs_discovery {
            let mut st = self.shared.write();
            if st.active && !st.ports_discovered && st.discovered_ports.is_empty() {
                st.refresh_ports();
            }
        }

        let state = self.shared.read();
        if !state.active {
            return Vec::new();
        }
        let i18n = pawsh_core::global_i18n().snapshot();

        let mut entries = Vec::new();
        let mut seen_ports = std::collections::HashSet::new();

        // 1. Saved serial profiles first (favorites sorted ahead)
        let mut profiles: Vec<&SerialProfile> = state
            .config
            .profiles
            .iter()
            .filter(|p| {
                q.is_empty()
                    || p.name.to_ascii_lowercase().contains(&q)
                    || p.port.to_ascii_lowercase().contains(&q)
                    || p.baud_rate.to_string().contains(&q)
                    || "serial".contains(&q)
            })
            .collect();
        profiles.sort_by(|a, b| {
            (!a.favorite)
                .cmp(&(!b.favorite))
                .then_with(|| a.display_name().cmp(&b.display_name()))
        });

        for profile in profiles {
            seen_ports.insert(profile.port.to_ascii_uppercase());
            entries.push(QuickConnectEntry {
                id: format!("serial:profile:{}", profile.id),
                provider_id: SERIAL_TRANSPORT_ID.to_string(),
                title: profile.display_name(),
                subtitle: profile.display_subtitle(),
                badge: Some(i18n.msg(SerialKey::QcBadgeSaved).into_owned()),
                icon_path: Some(ICON_SERIAL_PATH.to_string()),
                color_tag: profile.color_tag.clone(),
                favorite: profile.favorite,
                is_direct: false,
                target: profile.to_session_target(),
                edit_command: Some(CommandId::new(format!(
                    "{CMD_EDIT_PROFILE_PREFIX}{}",
                    profile.id
                ))),
                delete_command: Some(CommandId::new(format!(
                    "{CMD_DELETE_PROFILE_PREFIX}{}",
                    profile.id
                ))),
            });
        }

        // 2. Discovered local OS serial ports (skipping ones already listed as saved profiles)
        for discovered in &state.discovered_ports {
            let desc = discovered.description.as_deref().unwrap_or("");
            let matches = q.is_empty()
                || discovered.port.to_ascii_lowercase().contains(&q)
                || desc.to_ascii_lowercase().contains(&q)
                || "serial".contains(&q);
            if !matches || seen_ports.contains(&discovered.port.to_ascii_uppercase()) {
                continue;
            }
            let profile = state.config.profile_for_port(&discovered.port);
            let subtitle = if let Some(ref d) = discovered.description {
                format!("{} · {d}", profile.display_subtitle())
            } else {
                profile.display_subtitle()
            };
            entries.push(QuickConnectEntry {
                id: format!("serial:port:{}", discovered.port),
                provider_id: SERIAL_TRANSPORT_ID.to_string(),
                title: discovered.port.clone(),
                subtitle,
                badge: Some(i18n.msg(SerialKey::QcBadgePort).into_owned()),
                icon_path: Some(ICON_SERIAL_PATH.to_string()),
                color_tag: None,
                favorite: false,
                is_direct: false,
                target: profile.to_session_target(),
                edit_command: Some(CommandId::new(format!(
                    "{CMD_CONFIGURE_PORT_PREFIX}{}",
                    discovered.port
                ))),
                delete_command: None,
            });
        }

        entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DiscoveredSerialPort;

    #[test]
    fn quick_connect_parses_direct_serial_and_searches_profiles_and_ports() {
        let shared = Arc::new(RwLock::new(SerialSharedState::default()));
        {
            let mut st = shared.write();
            st.active = true;
            let mut esp = SerialProfile::new("COM3", 115_200);
            esp.name = "ESP32-S3".to_string();
            esp.favorite = true;
            st.config.profiles.push(esp);
            st.discovered_ports.push(DiscoveredSerialPort {
                port: "COM3".to_string(),
                description: Some("USBSER000".to_string()),
            });
            st.discovered_ports.push(DiscoveredSerialPort {
                port: "COM7".to_string(),
                description: Some("FTDI VCP".to_string()),
            });
        }

        let provider = SerialQuickConnectProvider::new(Arc::clone(&shared));
        assert_eq!(provider.provider_id(), "serial");

        let direct = provider
            .parse_direct_target("serial://COM5?baud=9600")
            .expect("direct URI");
        assert!(direct.is_direct);
        assert_eq!(direct.subtitle, "COM5 · 9600 8N1");

        let direct_shorthand = provider
            .parse_direct_target("/dev/ttyUSB0@57600")
            .expect("direct unix port");
        assert_eq!(direct_shorthand.subtitle, "/dev/ttyUSB0 · 57600 8N1");

        assert!(provider.parse_direct_target(">split").is_none());
        assert!(provider.parse_direct_target("example.com").is_none());

        let all = provider.search_entries("");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].title, "ESP32-S3");
        assert_eq!(all[1].title, "COM7");

        let ftdi = provider.search_entries("ftdi");
        assert_eq!(ftdi.len(), 1);
        assert_eq!(ftdi[0].title, "COM7");

        let meta = provider.provider_meta();
        assert_eq!(meta.provider_id, "serial");
        assert_eq!(meta.transport_schemes, vec!["serial"]);
        assert_eq!(
            meta.primary_create_command.as_ref().map(CommandId::as_str),
            Some(CMD_OPEN_PANEL)
        );
        assert_eq!(
            meta.refresh_command.as_ref().map(CommandId::as_str),
            Some(CMD_REFRESH_PORTS)
        );
        assert!(meta.show_when_empty_in_filter);

        let actions = provider.create_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].command_id.as_str(), CMD_OPEN_PANEL);
    }
}
