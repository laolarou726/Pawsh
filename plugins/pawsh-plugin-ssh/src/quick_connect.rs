//! Zero-coupling [`QuickConnectProvider`] implementation and direct SSH target parser
//! consumed dynamically by `pawsh.command_palette` (and the SSH sidebar quick-connect trigger).

use crate::CMD_NEW_HOST;
use crate::i18n::SshKey;
use crate::plugin::SshSharedState;
use parking_lot::RwLock;
use pawsh_plugin_api::{
    CommandId, ConnectionCreateAction, ConnectionProviderMeta, QuickConnectEntry,
    QuickConnectProvider,
};
use pawsh_ssh::{SSH_TRANSPORT_ID, SshAuthMethod, SshProfile, SshProfileSource};
use std::sync::Arc;

/// Parses a user-entered string into a clean `user@host[:port]` or `host[:port]` SSH target
/// when it looks like a direct SSH connection string (not a `>` command).
pub fn parse_quick_connect_target(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('>') {
        return None;
    }

    // Allow pasting `ssh user@host -p 2222` or `ssh user@host`
    if let Some(rest) = trimmed.strip_prefix("ssh ") {
        let rest = rest.trim();
        if rest.is_empty() {
            return None;
        }
        let mut target: Option<&str> = None;
        let mut port: Option<&str> = None;
        let mut iter = rest.split_whitespace();
        while let Some(tok) = iter.next() {
            if tok == "-p" {
                port = iter.next();
            } else if !tok.starts_with('-') && target.is_none() {
                target = Some(tok);
            }
        }
        if let Some(t) = target {
            if let Some(p) = port {
                return Some(format!("{t}:{p}"));
            }
            return Some(t.to_string());
        }
        return None;
    }

    // Reject whitespace inside raw target
    if trimmed.chars().any(char::is_whitespace) {
        return None;
    }

    // Do not hijack non-SSH URI schemes (e.g. `telnet://`, `tcp://`, `serial://`, `mosh://`,
    // `docker://`, `k8s://`, `tmux-cc://`, `mux://`) so their respective transport providers
    // handle them cleanly.
    if let Some((scheme, rest)) = trimmed.split_once("://") {
        if scheme.eq_ignore_ascii_case("ssh") {
            let cleaned = rest.trim_matches('/');
            if !cleaned.is_empty()
                && !cleaned.ends_with('@')
                && !cleaned.chars().any(char::is_whitespace)
            {
                return Some(cleaned.to_string());
            }
        }
        return None;
    }

    // Plausible direct target: `user@host`, `host:port`, IP/hostname with dot, or `localhost`
    let has_at = trimmed.contains('@');
    let has_colon = trimmed.contains(':');
    let has_dot = trimmed.contains('.');
    if has_at || has_colon || has_dot || trimmed.eq_ignore_ascii_case("localhost") {
        // Ensure host part after `@` isn't empty
        if let Some((_, host_part)) = trimmed.split_once('@')
            && host_part.is_empty()
        {
            return None;
        }
        return Some(trimmed.to_string());
    }

    None
}

/// Converts a raw direct SSH string (`user@host[:port]`, `ssh user@host -p 2222`,
/// `user@[::1]:2222`, `10.0.1.42`) into a ready-to-connect [`SshProfile`].
pub fn build_quick_connect_profile(raw: &str) -> Option<SshProfile> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let stripped = trimmed.strip_prefix("ssh ").unwrap_or(trimmed).trim();
    let tokens: Vec<&str> = stripped.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }

    let mut port: u16 = 22;
    let mut target_token: Option<&str> = None;
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i] == "-p" {
            if let Some(p_str) = tokens.get(i + 1)
                && let Ok(parsed) = p_str.parse::<u16>()
                && parsed > 0
            {
                port = parsed;
            }
            i += 2;
            continue;
        }
        if !tokens[i].starts_with('-') && target_token.is_none() {
            target_token = Some(tokens[i]);
        }
        i += 1;
    }

    let endpoint = target_token?;
    let default_user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "root".to_string());

    let (username, host_port) = match endpoint.split_once('@') {
        Some((u, hp)) if !u.is_empty() => (u.to_string(), hp),
        _ => (default_user, endpoint),
    };

    let (host, final_port) = if let Some(rest) = host_port.strip_prefix('[')
        && let Some((ipv6, after)) = rest.split_once(']')
    {
        let p = after
            .strip_prefix(':')
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|&n| n > 0)
            .unwrap_or(port);
        (ipv6.to_string(), p)
    } else if let Some((h, p_str)) = host_port.rsplit_once(':')
        && !h.is_empty()
        && !h.contains(':')
        && let Ok(parsed) = p_str.parse::<u16>()
        && parsed > 0
    {
        (h.to_string(), parsed)
    } else {
        (host_port.trim_matches(['[', ']']).to_string(), port)
    };

    if host.is_empty() {
        return None;
    }

    let label = if final_port == 22 {
        format!("{username}@{host}")
    } else {
        format!("{username}@{host}:{final_port}")
    };
    let mut profile = SshProfile::new(label, host, username);
    profile.port = final_port;
    profile.auth = SshAuthMethod::Auto;
    profile.source = SshProfileSource::QuickConnect;
    Some(profile)
}

/// Returns `true` if `profile` matches the case-insensitive query across
/// `name`, `host`, `username`, `display_address`, `group`, and `tags`
/// (supporting both direct substring matches and ordered subsequence fuzzy matching).
pub fn profile_matches_query(profile: &SshProfile, query: &str) -> bool {
    profile_match_score(profile, query).is_some()
}

/// Scores how well `profile` matches `query` (higher is better; `None` means no match).
pub fn profile_match_score(profile: &SshProfile, query: &str) -> Option<u32> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(100);
    }

    let addr = profile.display_address();
    let fields: [(&str, u32); 4] = [
        (&profile.name, 40),
        (&profile.host, 30),
        (&addr, 25),
        (&profile.username, 20),
    ];

    let mut best: Option<u32> = None;
    for (field, weight) in fields {
        if let Some(score) = match_field_score(field, &q, weight) {
            best = Some(best.map_or(score, |cur| cur.max(score)));
        }
    }

    if let Some(group) = &profile.group
        && let Some(score) = match_field_score(group, &q, 18)
    {
        best = Some(best.map_or(score, |cur| cur.max(score)));
    }

    for tag in &profile.tags {
        if let Some(score) = match_field_score(tag, &q, 15) {
            best = Some(best.map_or(score, |cur| cur.max(score)));
        }
    }

    best
}

fn match_field_score(haystack: &str, needle_lower: &str, base_weight: u32) -> Option<u32> {
    let h = haystack.to_ascii_lowercase();
    if h == needle_lower {
        return Some(base_weight + 100);
    }
    if h.starts_with(needle_lower) {
        return Some(base_weight + 70);
    }
    if h.contains(needle_lower) {
        return Some(base_weight + 45);
    }

    // Ordered fuzzy subsequence match for single-word queries (e.g. `papi` -> `prod-api`).
    if needle_lower.chars().any(char::is_whitespace) || needle_lower.len() < 2 {
        return None;
    }
    let mut h_chars = h.chars();
    let mut matched_gaps: u32 = 0;
    let mut started = false;
    for nc in needle_lower.chars() {
        let mut found = false;
        for hc in h_chars.by_ref() {
            if hc == nc {
                found = true;
                started = true;
                break;
            }
            if started {
                matched_gaps = matched_gaps.saturating_add(1);
            }
        }
        if !found {
            return None;
        }
    }
    Some(base_weight.saturating_add(20u32.saturating_sub(matched_gaps.min(20))))
}

/// [`QuickConnectProvider`] exposing saved SSH hosts, lazily loaded `~/.ssh/config` hosts,
/// and direct `user@host[:port]` parsing to `pawsh.command_palette` with zero coupling.
pub struct SshQuickConnectProvider {
    shared: Arc<RwLock<SshSharedState>>,
}

impl SshQuickConnectProvider {
    pub fn new(shared: Arc<RwLock<SshSharedState>>) -> Self {
        Self { shared }
    }
}

impl QuickConnectProvider for SshQuickConnectProvider {
    fn provider_id(&self) -> &'static str {
        SSH_TRANSPORT_ID
    }

    fn provider_meta(&self) -> ConnectionProviderMeta {
        ConnectionProviderMeta {
            provider_id: SSH_TRANSPORT_ID.to_string(),
            display_name: SshKey::SidebarSshSectionTitle.key().to_string(),
            short_name: SshKey::SidebarTypeSsh.key().to_string(),
            icon_path: Some("icons/server.svg".to_string()),
            transport_schemes: vec![SSH_TRANSPORT_ID.to_string()],
            primary_create_command: Some(CommandId::new(CMD_NEW_HOST)),
            refresh_command: None,
            priority: 10,
            show_when_empty_in_filter: true,
        }
    }

    fn create_actions(&self) -> Vec<ConnectionCreateAction> {
        vec![ConnectionCreateAction {
            id: CMD_NEW_HOST.to_string(),
            label: SshKey::MenuNewSsh.key().to_string(),
            description: Some(SshKey::MenuNewSshDesc.key().to_string()),
            icon_path: Some("icons/server.svg".to_string()),
            command_id: CommandId::new(CMD_NEW_HOST),
            shortcut_hint: Some(
                if cfg!(target_os = "macos") {
                    "⌘⇧H"
                } else {
                    "Ctrl+Shift+H"
                }
                .to_string(),
            ),
            priority: 10,
        }]
    }

    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
        let parsed_str = parse_quick_connect_target(query)?;
        let profile = build_quick_connect_profile(&parsed_str)?;
        let addr = profile.display_address();
        let target = profile.to_session_target();
        Some(QuickConnectEntry {
            id: format!("ssh:direct:{addr}"),
            provider_id: SSH_TRANSPORT_ID.to_string(),
            title: format!("Connect to {parsed_str}"),
            subtitle: addr,
            badge: Some("Quick SSH".to_string()),
            icon_path: Some("icons/zap.svg".to_string()),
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

        let state = self.shared.read();
        if !state.active {
            return Vec::new();
        }

        let mut scored: Vec<(u32, &Arc<SshProfile>)> = state
            .saved_profiles
            .iter()
            .chain(state.imported_profiles.iter())
            .filter_map(|p| profile_match_score(p, trimmed).map(|score| (score, p)))
            .collect();

        scored.sort_by(|(sa, pa), (sb, pb)| {
            (!pa.favorite)
                .cmp(&(!pb.favorite))
                .then_with(|| {
                    (pa.source != SshProfileSource::UserSaved)
                        .cmp(&(pb.source != SshProfileSource::UserSaved))
                })
                .then_with(|| sb.cmp(sa))
                .then_with(|| {
                    pa.name
                        .to_ascii_lowercase()
                        .cmp(&pb.name.to_ascii_lowercase())
                })
        });

        scored
            .into_iter()
            .map(|(_, profile)| {
                let badge = if profile.source == SshProfileSource::ImportedSshConfig {
                    Some("ssh_config".to_string())
                } else {
                    profile.group.clone()
                };
                QuickConnectEntry {
                    id: format!("ssh:profile:{}", profile.id.as_str()),
                    provider_id: SSH_TRANSPORT_ID.to_string(),
                    title: profile.display_name(),
                    subtitle: profile.display_address(),
                    badge,
                    icon_path: Some("icons/server.svg".to_string()),
                    color_tag: profile.color_tag.clone(),
                    favorite: profile.favorite,
                    is_direct: false,
                    target: profile.to_session_target(),
                    edit_command: None,
                    delete_command: None,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_connect_target_parsing_and_profile_building() {
        assert_eq!(
            parse_quick_connect_target("ubuntu@10.0.1.42"),
            Some("ubuntu@10.0.1.42".to_string())
        );
        assert_eq!(
            parse_quick_connect_target("admin@prod.example.com:2222"),
            Some("admin@prod.example.com:2222".to_string())
        );
        assert_eq!(
            parse_quick_connect_target("ssh root@192.168.1.5 -p 2200"),
            Some("root@192.168.1.5:2200".to_string())
        );
        assert_eq!(
            parse_quick_connect_target("ssh://ops@10.0.1.42:2222"),
            Some("ops@10.0.1.42:2222".to_string())
        );
        assert_eq!(parse_quick_connect_target("telnet://10.0.0.1"), None);
        assert_eq!(parse_quick_connect_target("tcp://127.0.0.1:6379"), None);
        assert_eq!(parse_quick_connect_target("serial://COM3"), None);
        assert_eq!(parse_quick_connect_target("mosh://alice@10.0.0.4"), None);
        assert_eq!(parse_quick_connect_target("docker://nginx"), None);
        assert_eq!(parse_quick_connect_target("mux://main"), None);
        assert_eq!(parse_quick_connect_target(">split"), None);
        assert_eq!(parse_quick_connect_target("user@"), None);
        assert_eq!(parse_quick_connect_target("prod"), None);

        let profile = build_quick_connect_profile("ops@bastion.corp:2222").unwrap();
        assert_eq!(profile.username, "ops");
        assert_eq!(profile.host, "bastion.corp");
        assert_eq!(profile.port, 2222);
        assert_eq!(profile.source, SshProfileSource::QuickConnect);

        let ipv6 = build_quick_connect_profile("root@[::1]:2200").unwrap();
        assert_eq!(ipv6.username, "root");
        assert_eq!(ipv6.host, "::1");
        assert_eq!(ipv6.port, 2200);
    }

    #[test]
    fn quick_connect_provider_fuzzy_matches_and_parses_direct_targets() {
        let shared = Arc::new(RwLock::new(SshSharedState::default()));
        {
            let mut st = shared.write();
            st.active = true;
            let mut prod = SshProfile::new("prod-api-01", "10.0.1.42", "deploy");
            prod.favorite = true;
            prod.group = Some("Production".into());
            st.saved_profiles.push(Arc::new(prod));
            st.saved_profiles
                .push(Arc::new(SshProfile::new("staging-db", "10.0.2.10", "ops")));
            let mut imp = SshProfile::new("jump-eu", "jump.eu.example.com", "admin");
            imp.source = SshProfileSource::ImportedSshConfig;
            st.imported_profiles.push(Arc::new(imp));
        }

        let provider = SshQuickConnectProvider::new(Arc::clone(&shared));
        assert_eq!(provider.provider_id(), "ssh");

        // Direct target parse (`user@host:2222`)
        let direct = provider
            .parse_direct_target("alice@10.9.8.7:2222")
            .expect("direct target");
        assert!(direct.is_direct);
        assert_eq!(direct.subtitle, "alice@10.9.8.7:2222");
        let decoded = SshProfile::from_session_target(&direct.target).unwrap();
        assert_eq!(decoded.port, 2222);
        assert_eq!(decoded.username, "alice");

        // Fuzzy subsequence match (`pa01` -> `prod-api-01`)
        let fuzzy = provider.search_entries("pa01");
        assert_eq!(fuzzy.len(), 1);
        assert_eq!(fuzzy[0].title, "prod-api-01");
        assert!(fuzzy[0].favorite);
        assert_eq!(fuzzy[0].badge.as_deref(), Some("Production"));

        // Imported ssh_config badge
        let imp_hits = provider.search_entries("jump");
        assert_eq!(imp_hits.len(), 1);
        assert_eq!(imp_hits[0].badge.as_deref(), Some("ssh_config"));

        // Command queries (`>...`) return no SSH entries
        assert_eq!(provider.search_entries(">split"), []);

        // Connection provider metadata & create action
        let meta = provider.provider_meta();
        assert_eq!(meta.provider_id, "ssh");
        assert_eq!(meta.transport_schemes, vec!["ssh"]);
        assert_eq!(
            meta.primary_create_command.as_ref().map(CommandId::as_str),
            Some(CMD_NEW_HOST)
        );
        assert!(meta.show_when_empty_in_filter);

        let actions = provider.create_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].command_id.as_str(), CMD_NEW_HOST);
    }
}
