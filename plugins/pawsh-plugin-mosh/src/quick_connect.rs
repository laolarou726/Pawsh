//! Zero-coupling [`QuickConnectProvider`] contributing saved Mosh profiles and direct
//! `mosh://[user@]host[:ssh_port]` parsing to the Command Palette.

use crate::i18n::MoshKey;
use crate::model::{MoshProfile, parse_mosh_quick_connect};
use crate::plugin::MoshSharedState;
use crate::{CMD_CONNECT, CMD_DELETE_PROFILE_PREFIX, CMD_EDIT_PROFILE_PREFIX, SCHEME_MOSH};
use parking_lot::RwLock;
use pawsh_plugin_api::{
    CommandId, ConnectionCreateAction, ConnectionProviderMeta, QuickConnectEntry,
    QuickConnectProvider,
};
use pawsh_ui::IconName;
use std::sync::Arc;

/// [`QuickConnectProvider`] exposing saved Mosh hosts and direct `mosh://` / `mosh ...` parsing.
pub struct MoshQuickConnectProvider {
    shared: Arc<RwLock<MoshSharedState>>,
}

impl MoshQuickConnectProvider {
    pub fn new(shared: Arc<RwLock<MoshSharedState>>) -> Self {
        Self { shared }
    }
}

impl QuickConnectProvider for MoshQuickConnectProvider {
    fn provider_id(&self) -> &'static str {
        SCHEME_MOSH
    }

    fn provider_meta(&self) -> ConnectionProviderMeta {
        ConnectionProviderMeta {
            provider_id: SCHEME_MOSH.to_string(),
            display_name: MoshKey::SidebarSectionTitle.key().to_string(),
            short_name: MoshKey::SidebarShortName.key().to_string(),
            icon_path: Some(IconName::Wifi.asset_path().to_string()),
            transport_schemes: vec![SCHEME_MOSH.to_string()],
            primary_create_command: Some(CommandId::new(CMD_CONNECT)),
            refresh_command: None,
            priority: 40,
            show_when_empty_in_filter: true,
        }
    }

    fn create_actions(&self) -> Vec<ConnectionCreateAction> {
        vec![ConnectionCreateAction {
            id: CMD_CONNECT.to_string(),
            label: MoshKey::MenuNewMosh.key().to_string(),
            description: Some(MoshKey::MenuNewMoshDesc.key().to_string()),
            icon_path: Some(IconName::Wifi.asset_path().to_string()),
            command_id: CommandId::new(CMD_CONNECT),
            shortcut_hint: Some(
                if cfg!(target_os = "macos") {
                    "⌘⌥M"
                } else {
                    "Ctrl+Alt+M"
                }
                .to_string(),
            ),
            priority: 40,
        }]
    }

    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
        let profile = parse_mosh_quick_connect(query)?;
        let addr = profile.display_address();
        Some(QuickConnectEntry {
            id: format!("mosh:direct:{addr}"),
            provider_id: SCHEME_MOSH.to_string(),
            title: format!("Mosh {addr}"),
            subtitle: format!(
                "UDP {} · predict={}",
                profile.udp_port_range, profile.predict
            ),
            badge: Some("Mosh".to_string()),
            icon_path: Some(IconName::Wifi.asset_path().to_string()),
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
        let st = self.shared.read();
        if !st.active {
            return Vec::new();
        }

        let q_lower = trimmed.to_ascii_lowercase();
        let mut scored: Vec<(u32, &MoshProfile)> = st
            .config
            .profiles
            .iter()
            .filter_map(|p| score_profile(p, &q_lower).map(|score| (score, p)))
            .collect();

        scored.sort_by(|(sa, pa), (sb, pb)| {
            (!pa.favorite)
                .cmp(&(!pb.favorite))
                .then_with(|| sb.cmp(sa))
                .then_with(|| {
                    pa.display_name()
                        .to_ascii_lowercase()
                        .cmp(&pb.display_name().to_ascii_lowercase())
                })
        });

        scored
            .into_iter()
            .map(|(_, profile)| QuickConnectEntry {
                id: format!("mosh:profile:{}", profile.id),
                provider_id: SCHEME_MOSH.to_string(),
                title: profile.display_name(),
                subtitle: format!(
                    "{} · UDP {}",
                    profile.display_address(),
                    profile.udp_port_range
                ),
                badge: Some("Mosh".to_string()),
                icon_path: Some(IconName::Wifi.asset_path().to_string()),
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

fn score_profile(p: &MoshProfile, q_lower: &str) -> Option<u32> {
    if q_lower.is_empty() {
        return Some(50);
    }
    let addr = p.display_address();
    let fields: [(&str, u32); 5] = [
        (&p.name, 40),
        (&p.host, 32),
        (&addr, 28),
        (p.username.as_deref().unwrap_or(""), 20),
        ("mosh udp roaming", 12),
    ];
    let mut best: Option<u32> = None;
    for (field, weight) in fields {
        if field.is_empty() {
            continue;
        }
        let h = field.to_ascii_lowercase();
        let score = if h == q_lower {
            Some(weight + 100)
        } else if h.starts_with(q_lower) {
            Some(weight + 70)
        } else if h.contains(q_lower) {
            Some(weight + 45)
        } else {
            None
        };
        if let Some(s) = score {
            best = Some(best.map_or(s, |cur| cur.max(s)));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_connect_matches_saved_profiles_and_direct_mosh_uris() {
        let shared = Arc::new(RwLock::new(MoshSharedState::default()));
        {
            let mut st = shared.write();
            st.active = true;
            let mut fav = MoshProfile::new("prod-edge.example.com");
            fav.name = "Edge Roam".to_string();
            fav.username = Some("ops".to_string());
            fav.favorite = true;
            st.config.profiles.push(fav);
            st.config.profiles.push(MoshProfile::new("dev.internal"));
        }

        let qc = MoshQuickConnectProvider::new(shared);
        assert_eq!(qc.provider_id(), "mosh");

        let direct = qc
            .parse_direct_target("mosh://alice@10.0.0.4:2222")
            .expect("direct mosh URI");
        assert!(direct.is_direct);
        assert_eq!(direct.target.transport_id, "mosh");

        let entries = qc.search_entries("");
        assert_eq!(entries.len(), 2);
        assert!(entries[0].favorite);
        assert_eq!(entries[0].title, "Edge Roam");
        assert_eq!(qc.search_entries(">palette"), Vec::new());

        let meta = qc.provider_meta();
        assert_eq!(meta.provider_id, "mosh");
        assert_eq!(meta.transport_schemes, vec!["mosh"]);
        assert_eq!(
            meta.primary_create_command.as_ref().map(CommandId::as_str),
            Some(CMD_CONNECT)
        );
        assert!(meta.show_when_empty_in_filter);

        let actions = qc.create_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].command_id.as_str(), CMD_CONNECT);
    }
}
