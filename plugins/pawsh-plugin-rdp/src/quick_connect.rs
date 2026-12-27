//! [`QuickConnectProvider`] surfacing saved RDP profiles and direct `rdp://`, `rdp host`,
//! `mstsc host` targets to Pawsh's unified sidebar and Command Palette.

use crate::config::{RdpProfile, parse_rdp_uri};
use crate::i18n::RdpKey;
use crate::plugin::RdpSharedState;
use crate::{CMD_DELETE_PROFILE_PREFIX, CMD_EDIT_PROFILE_PREFIX, CMD_OPEN_CONNECT, SCHEME_RDP};
use parking_lot::RwLock;
use pawsh_plugin_api::{
    CommandId, ConnectionCreateAction, ConnectionProviderMeta, QuickConnectEntry,
    QuickConnectProvider,
};
use pawsh_ui::IconName;
use std::sync::Arc;

/// Zero-coupling Quick Connect provider for `"pawsh.rdp"`.
pub struct RdpQuickConnectProvider {
    shared: Arc<RwLock<RdpSharedState>>,
}

impl RdpQuickConnectProvider {
    pub fn new(shared: Arc<RwLock<RdpSharedState>>) -> Self {
        Self { shared }
    }
}

impl QuickConnectProvider for RdpQuickConnectProvider {
    fn provider_id(&self) -> &'static str {
        SCHEME_RDP
    }

    fn provider_meta(&self) -> ConnectionProviderMeta {
        ConnectionProviderMeta {
            provider_id: SCHEME_RDP.to_string(),
            display_name: RdpKey::SidebarSectionTitle.key().to_string(),
            short_name: RdpKey::SidebarShortName.key().to_string(),
            icon_path: Some(IconName::Monitor.asset_path().to_string()),
            transport_schemes: vec![SCHEME_RDP.to_string()],
            primary_create_command: Some(CommandId::new(CMD_OPEN_CONNECT)),
            refresh_command: None,
            priority: 26,
            show_when_empty_in_filter: true,
        }
    }

    fn create_actions(&self) -> Vec<ConnectionCreateAction> {
        let shortcut = if cfg!(target_os = "macos") {
            "⌘⌥Y"
        } else {
            "Ctrl+Alt+Y"
        };
        vec![ConnectionCreateAction {
            id: CMD_OPEN_CONNECT.to_string(),
            label: RdpKey::MenuNewRdp.key().to_string(),
            description: Some(RdpKey::MenuNewRdpDesc.key().to_string()),
            icon_path: Some(IconName::Monitor.asset_path().to_string()),
            command_id: CommandId::new(CMD_OPEN_CONNECT),
            shortcut_hint: Some(shortcut.to_string()),
            priority: 26,
        }]
    }

    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
        let trimmed = query.trim();
        if trimmed.is_empty() || trimmed.starts_with('>') {
            return None;
        }
        let profile = parse_rdp_uri(trimmed).ok()?;
        let endpoint = profile.endpoint_string();
        let i18n = pawsh_core::global_i18n().snapshot();

        Some(QuickConnectEntry {
            id: format!("rdp:direct:{endpoint}"),
            provider_id: SCHEME_RDP.to_string(),
            title: i18n.fmt(RdpKey::qc_connect_rdp(&endpoint)),
            subtitle: profile.display_subtitle(),
            badge: Some(i18n.msg(RdpKey::QcBadgeRdp).into_owned()),
            icon_path: Some(IconName::Monitor.asset_path().to_string()),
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

        let mut matches: Vec<&RdpProfile> = state
            .config
            .profiles
            .iter()
            .filter(|p| {
                q.is_empty()
                    || p.name.to_ascii_lowercase().contains(&q)
                    || p.host.to_ascii_lowercase().contains(&q)
                    || p.port.to_string().contains(&q)
                    || p.username
                        .as_deref()
                        .is_some_and(|u| u.to_ascii_lowercase().contains(&q))
                    || p.domain
                        .as_deref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains(&q))
                    || "rdp".contains(&q)
            })
            .collect();

        matches.sort_by(|a, b| {
            (!a.favorite)
                .cmp(&(!b.favorite))
                .then_with(|| a.display_name().cmp(&b.display_name()))
        });

        let i18n = pawsh_core::global_i18n().snapshot();
        let badge = i18n.msg(RdpKey::QcBadgeRdp).into_owned();
        matches
            .into_iter()
            .map(|profile| QuickConnectEntry {
                id: format!("rdp:profile:{}", profile.id),
                provider_id: SCHEME_RDP.to_string(),
                title: profile.display_name(),
                subtitle: profile.display_subtitle(),
                badge: Some(badge.clone()),
                icon_path: Some(IconName::Monitor.asset_path().to_string()),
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
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RdpProfile;

    #[test]
    fn provider_meta_and_create_actions_match_contract() {
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let provider = RdpQuickConnectProvider::new(shared);
        assert_eq!(provider.provider_id(), SCHEME_RDP);

        let meta = provider.provider_meta();
        assert_eq!(meta.provider_id, SCHEME_RDP);
        assert_eq!(meta.priority, 26);
        assert!(meta.show_when_empty_in_filter);
        assert_eq!(meta.transport_schemes, vec![SCHEME_RDP.to_string()]);
        assert_eq!(
            meta.primary_create_command,
            Some(CommandId::new(CMD_OPEN_CONNECT))
        );

        let actions = provider.create_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].command_id, CommandId::new(CMD_OPEN_CONNECT));
    }

    #[test]
    fn direct_target_parses_uri_and_strips_embedded_passwords() {
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let provider = RdpQuickConnectProvider::new(shared);

        assert!(provider.parse_direct_target("").is_none());
        assert!(provider.parse_direct_target(">command").is_none());

        let direct = provider
            .parse_direct_target("rdp://CORP\\alice:LeakMeNot@10.20.30.40:3390")
            .expect("parse direct rdp uri");
        assert!(direct.is_direct);
        assert_eq!(direct.target.transport_id, SCHEME_RDP);
        let serialized = serde_json::to_string(&direct.target).expect("serialize target");
        assert!(!serialized.contains("LeakMeNot"));

        let mstsc = provider
            .parse_direct_target("mstsc win-box.lan 3389")
            .expect("parse mstsc shorthand");
        assert!(mstsc.is_direct);
        assert_eq!(mstsc.target.transport_id, SCHEME_RDP);
    }

    #[test]
    fn search_entries_filters_and_sorts_favorites_first() {
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        {
            let mut st = shared.write();
            st.active = true;
            let mut p1 = RdpProfile::new("alpha.lan", 3389);
            p1.name = "Alpha Box".to_string();
            p1.favorite = false;
            let mut p2 = RdpProfile::new("zeta.lan", 3389);
            p2.name = "Zeta Prod".to_string();
            p2.favorite = true;
            st.config.profiles.push(p1);
            st.config.profiles.push(p2);
        }
        let provider = RdpQuickConnectProvider::new(Arc::clone(&shared));

        let all = provider.search_entries("");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].title, "Zeta Prod");
        assert!(all[0].favorite);
        assert_eq!(all[1].title, "Alpha Box");

        let filtered = provider.search_entries("alpha");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].title, "Alpha Box");

        assert_eq!(provider.search_entries(">palette").len(), 0);

        // Inactive plugin returns zero entries.
        shared.write().active = false;
        assert_eq!(provider.search_entries("").len(), 0);
    }
}
