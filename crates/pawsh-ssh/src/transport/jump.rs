//! Multi-hop OpenSSH `ProxyJump` parser, alias/transitive chain resolver with strict
//! circular-hop guard (`MAX_JUMP_HOPS = 8`), and chained `russh` `direct-tcpip` dialer.

use crate::types::{SshAuthMethod, SshProfile};
use pawsh_core::TransportError;
use std::collections::HashSet;

/// Hard depth limit for chained `ProxyJump` hops to prevent runaway nesting or DoS.
pub const MAX_JUMP_HOPS: usize = 8;

/// Single parsed hop token from a `ProxyJump` comma-separated directive (`[user@]host[:port]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpHop {
    /// Original host token before alias resolution (e.g. `"bastion"`).
    pub raw_host: String,
    /// Explicit `user@` override if specified in the hop token.
    pub explicit_user: Option<String>,
    /// Explicit `:port` override if specified in the hop token.
    pub explicit_port: Option<u16>,
}

/// Resolves a jump-host alias (from saved Pawsh profiles and/or `~/.ssh/config`) into a full [`SshProfile`].
pub trait JumpHostResolver: Send + Sync {
    fn resolve_alias(&self, alias: &str) -> Option<SshProfile>;
}

/// Resolver that performs no alias lookups (treats every jump token as a literal hostname).
#[derive(Default)]
pub struct NoopJumpHostResolver;

impl JumpHostResolver for NoopJumpHostResolver {
    fn resolve_alias(&self, _alias: &str) -> Option<SshProfile> {
        None
    }
}

/// In-memory [`JumpHostResolver`] backed by saved & imported [`SshProfile`] lists.
#[derive(Clone, Default)]
pub struct ProfileJumpHostResolver {
    profiles: Vec<SshProfile>,
}

impl ProfileJumpHostResolver {
    pub fn new(profiles: Vec<SshProfile>) -> Self {
        Self { profiles }
    }

    /// Loads default `~/.ssh/config` profiles into a resolver (never fails on missing file).
    pub fn from_default_ssh_config() -> Self {
        let profiles = crate::ssh_config::SshConfigLoader::load_default().unwrap_or_default();
        Self { profiles }
    }
}

impl JumpHostResolver for ProfileJumpHostResolver {
    fn resolve_alias(&self, alias: &str) -> Option<SshProfile> {
        self.profiles
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(alias))
            .cloned()
    }
}

/// Parses an OpenSSH `ProxyJump` directive (`hop1,user@hop2:2222,[::1]:2200`) into ordered [`JumpHop`]s.
///
/// Returns an empty `Vec` if `spec` is empty or `"none"` (case-insensitive).
pub fn parse_jump_chain(spec: &str) -> Result<Vec<JumpHop>, TransportError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }

    let mut hops = Vec::new();
    for raw_hop in trimmed.split(',') {
        let tok = raw_hop.trim();
        if tok.is_empty() {
            continue;
        }
        if tok.eq_ignore_ascii_case("none") {
            return Ok(Vec::new());
        }

        let (explicit_user, host_port) = match tok.split_once('@') {
            Some((u, rest)) if !u.trim().is_empty() => (Some(u.trim().to_string()), rest.trim()),
            Some((_, rest)) => (None, rest.trim()),
            None => (None, tok),
        };

        let (raw_host, explicit_port) = if let Some(rest) = host_port.strip_prefix('[') {
            let Some((ipv6, after)) = rest.split_once(']') else {
                return Err(TransportError::ConnectionFailed(format!(
                    "invalid IPv6 ProxyJump hop '{tok}': missing closing ']'"
                )));
            };
            let port = if let Some(port_str) = after.strip_prefix(':') {
                let p = port_str
                    .parse::<u16>()
                    .ok()
                    .filter(|&p| p > 0)
                    .ok_or_else(|| {
                        TransportError::ConnectionFailed(format!(
                            "invalid port in ProxyJump hop '{tok}'"
                        ))
                    })?;
                Some(p)
            } else if after.is_empty() {
                None
            } else {
                return Err(TransportError::ConnectionFailed(format!(
                    "unexpected suffix in ProxyJump hop '{tok}'"
                )));
            };
            (ipv6.to_string(), port)
        } else if let Some((host, port_str)) = host_port.rsplit_once(':')
            && !host.contains(':')
        {
            let p = port_str
                .parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .ok_or_else(|| {
                    TransportError::ConnectionFailed(format!(
                        "invalid port in ProxyJump hop '{tok}'"
                    ))
                })?;
            (host.to_string(), Some(p))
        } else {
            (host_port.to_string(), None)
        };

        if raw_host.is_empty() {
            return Err(TransportError::ConnectionFailed(format!(
                "empty host in ProxyJump hop '{tok}'"
            )));
        }

        hops.push(JumpHop {
            raw_host,
            explicit_user,
            explicit_port,
        });
    }

    if hops.len() > MAX_JUMP_HOPS {
        return Err(TransportError::ConnectionFailed(format!(
            "ProxyJump chain has {} hops (maximum allowed is {MAX_JUMP_HOPS})",
            hops.len()
        )));
    }

    Ok(hops)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct HopEndpointKey {
    host: String,
    port: u16,
    username: String,
}

impl HopEndpointKey {
    fn from_profile(p: &SshProfile) -> Self {
        Self {
            host: p.host.trim().to_ascii_lowercase(),
            port: p.port,
            username: p.username.trim().to_string(),
        }
    }
}

/// Resolves the complete ordered list of jump-host [`SshProfile`]s (outermost hop first,
/// innermost hop immediately preceding `target` last), expanding both comma-separated chains
/// and transitive alias `ProxyJump` rules while enforcing cycle detection and [`MAX_JUMP_HOPS`].
pub fn resolve_jump_chain(
    target: &SshProfile,
    resolver: &dyn JumpHostResolver,
) -> Result<Vec<SshProfile>, TransportError> {
    let Some(ref raw_jump) = target.jump_host else {
        return Ok(Vec::new());
    };
    let parsed = parse_jump_chain(raw_jump)?;
    if parsed.is_empty() {
        return Ok(Vec::new());
    }

    let mut visited_endpoints: HashSet<HopEndpointKey> = HashSet::new();
    let mut visited_aliases: HashSet<String> = HashSet::new();
    visited_endpoints.insert(HopEndpointKey::from_profile(target));
    if !target.name.trim().is_empty() {
        visited_aliases.insert(target.name.trim().to_ascii_lowercase());
    }

    let mut resolved = Vec::new();
    expand_hops(
        &parsed,
        target,
        resolver,
        &mut visited_endpoints,
        &mut visited_aliases,
        &mut resolved,
    )?;

    Ok(resolved)
}

fn expand_hops(
    hops: &[JumpHop],
    parent_profile: &SshProfile,
    resolver: &dyn JumpHostResolver,
    visited_endpoints: &mut HashSet<HopEndpointKey>,
    visited_aliases: &mut HashSet<String>,
    out: &mut Vec<SshProfile>,
) -> Result<(), TransportError> {
    for hop in hops {
        let alias_key = hop.raw_host.trim().to_ascii_lowercase();
        let mut hop_profile = if let Some(mut matched) = resolver.resolve_alias(&hop.raw_host) {
            if let Some(ref u) = hop.explicit_user {
                matched.username.clone_from(u);
            }
            if let Some(p) = hop.explicit_port {
                matched.port = p;
            }
            matched
        } else {
            let mut p = SshProfile::new(
                hop.raw_host.clone(),
                hop.raw_host.clone(),
                hop.explicit_user
                    .clone()
                    .unwrap_or_else(|| parent_profile.username.clone()),
            );
            p.port = hop.explicit_port.unwrap_or(22);
            p.auth = SshAuthMethod::Auto;
            p.identity_file.clone_from(&parent_profile.identity_file);
            p.identity_files.clone_from(&parent_profile.identity_files);
            p.agent = parent_profile.agent.clone();
            p.keepalive_interval_secs = parent_profile.keepalive_interval_secs;
            p.keepalive_max = parent_profile.keepalive_max;
            p
        };

        // Inherit proxy on outermost hop only if the hop didn't specify one itself and parent did.
        if hop_profile.proxy.is_none() && out.is_empty() && hop_profile.jump_host.is_none() {
            hop_profile.proxy.clone_from(&parent_profile.proxy);
        }

        let endpoint_key = HopEndpointKey::from_profile(&hop_profile);
        if visited_endpoints.contains(&endpoint_key) || visited_aliases.contains(&alias_key) {
            return Err(TransportError::ConnectionFailed(format!(
                "circular ProxyJump detected involving '{}' ({}@{}:{})",
                hop.raw_host, hop_profile.username, hop_profile.host, hop_profile.port
            )));
        }

        visited_endpoints.insert(endpoint_key);
        visited_aliases.insert(alias_key);

        // If this hop itself defines a transitive `ProxyJump`, expand its ancestors FIRST
        // so the returned Vec is strictly outermost -> innermost.
        if let Some(ref nested_jump) = hop_profile.jump_host.clone() {
            let nested_hops = parse_jump_chain(nested_jump)?;
            if !nested_hops.is_empty() {
                expand_hops(
                    &nested_hops,
                    &hop_profile,
                    resolver,
                    visited_endpoints,
                    visited_aliases,
                    out,
                )?;
            }
        }

        if out.len() >= MAX_JUMP_HOPS {
            return Err(TransportError::ConnectionFailed(format!(
                "ProxyJump chain exceeds maximum depth of {MAX_JUMP_HOPS} hops"
            )));
        }

        // Prevent accidental re-expansion later.
        hop_profile.jump_host = None;
        out.push(hop_profile);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_hop_and_ipv6_jump_specs() {
        let hops = parse_jump_chain("bastion,ops@gw.internal:2222,admin@[::1]:2200").unwrap();
        assert_eq!(hops.len(), 3);
        assert_eq!(hops[0].raw_host, "bastion");
        assert_eq!(hops[0].explicit_user, None);
        assert_eq!(hops[0].explicit_port, None);
        assert_eq!(hops[1].raw_host, "gw.internal");
        assert_eq!(hops[1].explicit_user.as_deref(), Some("ops"));
        assert_eq!(hops[1].explicit_port, Some(2222));
        assert_eq!(hops[2].raw_host, "::1");
        assert_eq!(hops[2].explicit_user.as_deref(), Some("admin"));
        assert_eq!(hops[2].explicit_port, Some(2200));

        assert_eq!(parse_jump_chain("none").unwrap(), []);
        assert_eq!(parse_jump_chain("").unwrap(), []);
    }

    #[test]
    fn resolves_transitive_aliases_outermost_first() {
        let mut hop1 = SshProfile::new("outer-bastion", "203.0.113.10", "jump1");
        hop1.port = 2201;

        let mut hop2 = SshProfile::new("inner-gw", "10.0.1.5", "jump2");
        hop2.port = 2202;
        hop2.jump_host = Some("outer-bastion".into());

        let mut target = SshProfile::new("prod-db", "10.0.2.99", "deploy");
        target.jump_host = Some("inner-gw".into());

        let resolver = ProfileJumpHostResolver::new(vec![hop1, hop2]);
        let chain = resolve_jump_chain(&target, &resolver).unwrap();
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0].host, "203.0.113.10");
        assert_eq!(chain[0].port, 2201);
        assert_eq!(chain[1].host, "10.0.1.5");
        assert_eq!(chain[1].port, 2202);
    }

    #[test]
    fn detects_direct_and_indirect_circular_proxy_jumps() {
        let mut a = SshProfile::new("hop-a", "10.0.0.1", "ops");
        a.jump_host = Some("hop-b".into());
        let mut b = SshProfile::new("hop-b", "10.0.0.2", "ops");
        b.jump_host = Some("hop-a".into());
        let mut target = SshProfile::new("target", "10.0.0.3", "ops");
        target.jump_host = Some("hop-a".into());

        let resolver = ProfileJumpHostResolver::new(vec![a, b]);
        let err = resolve_jump_chain(&target, &resolver).unwrap_err();
        assert!(err.to_string().contains("circular ProxyJump"));
    }

    #[test]
    fn enforces_max_jump_hops_cap() {
        let spec = (1..=MAX_JUMP_HOPS + 1)
            .map(|i| format!("hop{i}.example.com"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(parse_jump_chain(&spec).is_err());
    }
}
