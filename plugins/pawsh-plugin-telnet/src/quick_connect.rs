//! [`QuickConnectProvider`] exposing saved Telnet / Raw TCP hosts and direct
//! `telnet://`, `tcp://`, `telnet host [port]`, `tcp host port`, `nc host port` parsing.

use crate::config::{
    TCP_TRANSPORT_ID, TELNET_TRANSPORT_ID, TelnetProfile, TransportMode, parse_telnet_or_tcp_uri,
};
use crate::i18n::TelnetKey;
use crate::plugin::TelnetSharedState;
use crate::{
    CMD_CONNECT, CMD_CONNECT_RAW_TCP, CMD_DELETE_HOST_PREFIX, CMD_EDIT_HOST_PREFIX,
    ICON_TELNET_PATH,
};
use parking_lot::RwLock;
use pawsh_plugin_api::{
    CommandId, ConnectionCreateAction, ConnectionProviderMeta, QuickConnectEntry,
    QuickConnectProvider,
};
use std::sync::Arc;

/// Zero-coupling Quick Connect provider for `pawsh.telnet`.
pub struct TelnetQuickConnectProvider {
    shared: Arc<RwLock<TelnetSharedState>>,
}

impl TelnetQuickConnectProvider {
    pub fn new(shared: Arc<RwLock<TelnetSharedState>>) -> Self {
        Self { shared }
    }
}

impl QuickConnectProvider for TelnetQuickConnectProvider {
    fn provider_id(&self) -> &'static str {
        TELNET_TRANSPORT_ID
    }

    fn provider_meta(&self) -> ConnectionProviderMeta {
        ConnectionProviderMeta {
            provider_id: TELNET_TRANSPORT_ID.to_string(),
            display_name: TelnetKey::SidebarSectionTitle.key().to_string(),
            short_name: TelnetKey::SidebarShortName.key().to_string(),
            icon_path: Some(ICON_TELNET_PATH.to_string()),
            transport_schemes: vec![
                TELNET_TRANSPORT_ID.to_string(),
                TCP_TRANSPORT_ID.to_string(),
            ],
            primary_create_command: Some(CommandId::new(CMD_CONNECT)),
            refresh_command: None,
            priority: 20,
            show_when_empty_in_filter: true,
        }
    }

    fn create_actions(&self) -> Vec<ConnectionCreateAction> {
        vec![
            ConnectionCreateAction {
                id: CMD_CONNECT.to_string(),
                label: TelnetKey::MenuNewTelnet.key().to_string(),
                description: Some(TelnetKey::MenuNewTelnetDesc.key().to_string()),
                icon_path: Some(ICON_TELNET_PATH.to_string()),
                command_id: CommandId::new(CMD_CONNECT),
                shortcut_hint: None,
                priority: 20,
            },
            ConnectionCreateAction {
                id: CMD_CONNECT_RAW_TCP.to_string(),
                label: TelnetKey::MenuNewRawTcp.key().to_string(),
                description: Some(TelnetKey::MenuNewRawTcpDesc.key().to_string()),
                icon_path: Some(ICON_TELNET_PATH.to_string()),
                command_id: CommandId::new(CMD_CONNECT_RAW_TCP),
                shortcut_hint: None,
                priority: 21,
            },
        ]
    }

    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
        let trimmed = query.trim();
        if trimmed.is_empty() || trimmed.starts_with('>') {
            return None;
        }
        let profile = parse_telnet_or_tcp_uri(trimmed).ok()?;
        let endpoint = profile.endpoint_string();
        let i18n = pawsh_core::global_i18n().snapshot();
        let (title, badge_key) = match profile.mode {
            TransportMode::Telnet => (
                i18n.fmt(TelnetKey::qc_connect_telnet(&endpoint)),
                TelnetKey::QcBadgeTelnet,
            ),
            TransportMode::RawTcp => (
                i18n.fmt(TelnetKey::qc_connect_tcp(&endpoint)),
                TelnetKey::QcBadgeRawTcp,
            ),
        };

        Some(QuickConnectEntry {
            id: format!("telnet:direct:{}:{endpoint}", profile.mode.scheme()),
            provider_id: TELNET_TRANSPORT_ID.to_string(),
            title,
            subtitle: profile.display_subtitle(),
            badge: Some(i18n.msg(badge_key).into_owned()),
            icon_path: Some(ICON_TELNET_PATH.to_string()),
            color_tag: None,
            favorite: false,
            is_direct: true,
            target: profile.to_session_target(),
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

        let state = self.shared.read();
        if !state.active {
            return Vec::new();
        }

        let mut matches: Vec<&TelnetProfile> = state
            .config
            .hosts
            .iter()
            .filter(|h| {
                q.is_empty()
                    || h.name.to_ascii_lowercase().contains(&q)
                    || h.host.to_ascii_lowercase().contains(&q)
                    || h.port.to_string().contains(&q)
                    || h.mode.scheme().contains(&q)
            })
            .collect();

        matches.sort_by(|a, b| {
            (!a.favorite)
                .cmp(&(!b.favorite))
                .then_with(|| a.display_name().cmp(&b.display_name()))
        });

        let i18n = pawsh_core::global_i18n().snapshot();
        matches
            .into_iter()
            .map(|host| {
                let badge_key = match host.mode {
                    TransportMode::Telnet => TelnetKey::QcBadgeTelnet,
                    TransportMode::RawTcp => TelnetKey::QcBadgeRawTcp,
                };
                QuickConnectEntry {
                    id: format!("telnet:host:{}", host.id),
                    provider_id: TELNET_TRANSPORT_ID.to_string(),
                    title: host.display_name(),
                    subtitle: host.display_subtitle(),
                    badge: Some(i18n.msg(badge_key).into_owned()),
                    icon_path: Some(ICON_TELNET_PATH.to_string()),
                    color_tag: host.color_tag.clone(),
                    favorite: host.favorite,
                    is_direct: false,
                    target: host.to_session_target(),
                    edit_command: Some(CommandId::new(format!(
                        "{CMD_EDIT_HOST_PREFIX}{}",
                        host.id
                    ))),
                    delete_command: Some(CommandId::new(format!(
                        "{CMD_DELETE_HOST_PREFIX}{}",
                        host.id
                    ))),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_connect_parses_telnet_and_tcp_targets_and_searches_saved_hosts() {
        let shared = Arc::new(RwLock::new(TelnetSharedState::default()));
        {
            let mut st = shared.write();
            st.active = true;
            let mut sw = TelnetProfile::telnet("10.0.0.1", 23);
            sw.name = "Core Switch".to_string();
            sw.favorite = true;
            let mut redis = TelnetProfile::raw_tcp("127.0.0.1", 6379);
            redis.name = "Local Redis".to_string();
            st.config.hosts.push(sw);
            st.config.hosts.push(redis);
        }

        let provider = TelnetQuickConnectProvider::new(Arc::clone(&shared));
        let d1 = provider
            .parse_direct_target("telnet://192.168.10.1:2323")
            .unwrap();
        assert!(d1.is_direct);
        assert_eq!(d1.target.transport_id, "telnet");

        let d2 = provider
            .parse_direct_target("tcp://127.0.0.1:6379")
            .unwrap();
        assert_eq!(d2.target.transport_id, "tcp");

        let d3 = provider.parse_direct_target("nc 10.0.0.2 80").unwrap();
        assert_eq!(d3.target.transport_id, "tcp");

        assert!(provider.parse_direct_target(">split").is_none());

        let all = provider.search_entries("");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].title, "Core Switch");

        let redis_hits = provider.search_entries("6379");
        assert_eq!(redis_hits.len(), 1);
        assert_eq!(redis_hits[0].title, "Local Redis");

        let meta = provider.provider_meta();
        assert_eq!(meta.provider_id, "telnet");
        assert_eq!(meta.transport_schemes, vec!["telnet", "tcp"]);
        assert_eq!(
            meta.primary_create_command.as_ref().map(CommandId::as_str),
            Some(CMD_CONNECT)
        );
        assert!(meta.show_when_empty_in_filter);

        let actions = provider.create_actions();
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].command_id.as_str(), CMD_CONNECT);
        assert_eq!(actions[1].command_id.as_str(), CMD_CONNECT_RAW_TCP);
    }
}
