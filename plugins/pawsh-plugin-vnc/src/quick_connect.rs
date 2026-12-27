//! [`QuickConnectProvider`] exposing saved VNC hosts and direct `vnc://`, `vncs://`,
//! and `vnc host[:display|:port]` quick-connect parsing to Pawsh's Command Palette and unified
//! connections sidebar with zero cross-plugin coupling.

use crate::{CMD_DELETE_HOST_PREFIX, CMD_EDIT_HOST_PREFIX, CMD_OPEN_CONNECT};
use crate::config::{
    VNC_TRANSPORT_ID, VNCS_TRANSPORT_ID, VncProfile, VncSecurityMode, parse_vnc_uri,
};
use crate::i18n::VncKey;
use crate::plugin::VncSharedState;
use parking_lot::RwLock;
use pawsh_plugin_api::{
    CommandId, ConnectionCreateAction, ConnectionProviderMeta, QuickConnectEntry,
    QuickConnectProvider,
};
use pawsh_ui::IconName;
use std::sync::Arc;

/// Zero-coupling Quick Connect provider for `"pawsh.vnc"`.
pub struct VncQuickConnectProvider {
    shared: Arc<RwLock<VncSharedState>>,
}

impl VncQuickConnectProvider {
    pub fn new(shared: Arc<RwLock<VncSharedState>>) -> Self {
        Self { shared }
    }
}

impl QuickConnectProvider for VncQuickConnectProvider {
    fn provider_id(&self) -> &'static str {
        VNC_TRANSPORT_ID
    }

    fn provider_meta(&self) -> ConnectionProviderMeta {
        ConnectionProviderMeta {
            provider_id: VNC_TRANSPORT_ID.to_string(),
            display_name: VncKey::SidebarSectionTitle.key().to_string(),
            short_name: VncKey::SidebarShortName.key().to_string(),
            icon_path: Some(IconName::ScreenShare.asset_path().to_string()),
            transport_schemes: vec![VNC_TRANSPORT_ID.to_string(), VNCS_TRANSPORT_ID.to_string()],
            primary_create_command: Some(CommandId::new(CMD_OPEN_CONNECT)),
            refresh_command: None,
            priority: 25,
            show_when_empty_in_filter: true,
        }
    }

    fn create_actions(&self) -> Vec<ConnectionCreateAction> {
        #[cfg(target_os = "macos")]
        let shortcut = Some("⌘⌥V".to_string());
        #[cfg(not(target_os = "macos"))]
        let shortcut = Some("Ctrl+Alt+V".to_string());

        vec![ConnectionCreateAction {
            id: CMD_OPEN_CONNECT.to_string(),
            label: VncKey::MenuNewVnc.key().to_string(),
            description: Some(VncKey::MenuNewVncDesc.key().to_string()),
            icon_path: Some(IconName::ScreenShare.asset_path().to_string()),
            command_id: CommandId::new(CMD_OPEN_CONNECT),
            shortcut_hint: shortcut,
            priority: 25,
        }]
    }

    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
        let trimmed = query.trim();
        if trimmed.is_empty() || trimmed.starts_with('>') {
            return None;
        }
        let mut profile = parse_vnc_uri(trimmed).ok()?;
        // Inherit global encoding/display defaults for ad-hoc quick connect URIs when not set.
        let defaults = self.shared.read().config.clone();
        if profile.security_mode == VncSecurityMode::Auto {
            profile.security_mode = defaults.default_security_mode;
        }
        profile.tls_cert_policy = defaults.default_tls_cert_policy;
        let endpoint = profile.endpoint_string();
        let i18n = pawsh_core::global_i18n().snapshot();
        let badge_key = if profile.security_mode == VncSecurityMode::TlsWrapper {
            VncKey::QcBadgeVncs
        } else {
            VncKey::QcBadgeVnc
        };

        Some(QuickConnectEntry {
            id: format!("vnc:direct:{}:{endpoint}", profile.scheme()),
            provider_id: VNC_TRANSPORT_ID.to_string(),
            title: i18n.fmt(VncKey::qc_connect_vnc(&endpoint)),
            subtitle: profile.display_subtitle(),
            badge: Some(i18n.msg(badge_key).into_owned()),
            icon_path: Some(IconName::ScreenShare.asset_path().to_string()),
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

        let mut matches: Vec<&VncProfile> = state
            .config
            .hosts
            .iter()
            .filter(|h| {
                q.is_empty()
                    || h.name.to_ascii_lowercase().contains(&q)
                    || h.host.to_ascii_lowercase().contains(&q)
                    || h.port.to_string().contains(&q)
                    || h.scheme().contains(&q)
                    || "vnc".contains(&q)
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
                let badge_key = if matches!(
                    host.security_mode,
                    VncSecurityMode::TlsWrapper | VncSecurityMode::RequireTls
                ) {
                    VncKey::QcBadgeVncs
                } else {
                    VncKey::QcBadgeVnc
                };
                QuickConnectEntry {
                    id: format!("vnc:host:{}", host.id),
                    provider_id: VNC_TRANSPORT_ID.to_string(),
                    title: host.display_name(),
                    subtitle: host.display_subtitle(),
                    badge: Some(i18n.msg(badge_key).into_owned()),
                    icon_path: Some(IconName::ScreenShare.asset_path().to_string()),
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
    fn quick_connect_parses_vnc_targets_and_searches_saved_hosts() {
        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        {
            let mut st = shared.write();
            st.active = true;
            let mut h1 = VncProfile::new("10.0.0.10", 5900);
            h1.name = "Dev Ubuntu".to_string();
            h1.favorite = true;
            let mut h2 = VncProfile::new("10.0.0.11", 5901);
            h2.name = "Proxmox Console".to_string();
            st.config.hosts.push(h2);
            st.config.hosts.push(h1);
        }

        let provider = VncQuickConnectProvider::new(Arc::clone(&shared));
        let direct = provider.parse_direct_target("vnc://192.168.1.5:1").unwrap();
        assert!(direct.is_direct);
        assert_eq!(direct.target.transport_id, "vnc");
        assert!(direct.subtitle.contains("5901"));

        let tls_direct = provider
            .parse_direct_target("vncs://10.0.0.2:5900")
            .unwrap();
        assert_eq!(tls_direct.target.transport_id, "vncs");

        assert!(provider.parse_direct_target(">split").is_none());

        let all = provider.search_entries("");
        assert_eq!(all.len(), 2);
        // Favorite sorts first.
        assert_eq!(all[0].title, "Dev Ubuntu");

        let hit = provider.search_entries("5901");
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].title, "Proxmox Console");
    }
}
