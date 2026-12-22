//! Structured Mosh profile models, URI parser, UDP port range validator, and plugin config.

use crate::SCHEME_MOSH;
use crate::i18n::MoshKey;
use pawsh_core::{SessionTarget, TransportError};
use pawsh_ui::IconName;
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Mosh local speculative echo prediction mode (`--predict=<mode>`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoshPredictMode {
    #[default]
    Adaptive,
    Always,
    Never,
    Experimental,
}

impl MoshPredictMode {
    pub const ALL: [Self; 4] = [
        Self::Adaptive,
        Self::Always,
        Self::Never,
        Self::Experimental,
    ];

    #[inline]
    pub const fn cli_value(self) -> &'static str {
        match self {
            Self::Adaptive => "adaptive",
            Self::Always => "always",
            Self::Never => "never",
            Self::Experimental => "experimental",
        }
    }

    #[inline]
    pub const fn message_key(self) -> MoshKey {
        match self {
            Self::Adaptive => MoshKey::PredictAdaptive,
            Self::Always => MoshKey::PredictAlways,
            Self::Never => MoshKey::PredictNever,
            Self::Experimental => MoshKey::PredictExperimental,
        }
    }

    #[inline]
    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "adaptive" => Ok(Self::Adaptive),
            "always" => Ok(Self::Always),
            "never" => Ok(Self::Never),
            "experimental" => Ok(Self::Experimental),
            other => Err(format!(
                "invalid mosh predict mode '{other}' (expected adaptive, always, never, or experimental)"
            )),
        }
    }
}

impl fmt::Display for MoshPredictMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.cli_value())
    }
}

/// UDP port or inclusive port range (`60000:61000`) passed via `mosh -p`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MoshUdpPortRange {
    pub start: u16,
    #[serde(default)]
    pub end: Option<u16>,
}

impl Default for MoshUdpPortRange {
    fn default() -> Self {
        Self {
            start: 60000,
            end: Some(61000),
        }
    }
}

impl MoshUdpPortRange {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(Self::default());
        }
        if let Some((a, b)) = trimmed.split_once(':') {
            let start = a
                .trim()
                .parse::<u16>()
                .map_err(|_| format!("invalid UDP start port '{a}'"))?;
            let end = b
                .trim()
                .parse::<u16>()
                .map_err(|_| format!("invalid UDP end port '{b}'"))?;
            if start == 0 || end == 0 || start > end {
                return Err(format!(
                    "invalid UDP port range '{trimmed}' (must be 1..=65535 with start <= end)"
                ));
            }
            Ok(Self {
                start,
                end: Some(end),
            })
        } else {
            let port = trimmed
                .parse::<u16>()
                .map_err(|_| format!("invalid UDP port '{trimmed}'"))?;
            if port == 0 {
                return Err("UDP port must be between 1 and 65535".to_string());
            }
            Ok(Self {
                start: port,
                end: None,
            })
        }
    }

    pub fn to_cli_arg(self) -> String {
        match self.end {
            Some(end) if end >= self.start => format!("{}:{end}", self.start),
            _ => self.start.to_string(),
        }
    }

    pub fn is_valid(self) -> bool {
        self.start > 0 && self.end.is_none_or(|e| e >= self.start)
    }
}

impl fmt::Display for MoshUdpPortRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_cli_arg())
    }
}

/// Saved or ad-hoc Mosh roaming connection profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MoshProfile {
    pub id: String,
    pub name: String,
    pub host: String,
    #[serde(default)]
    pub username: Option<String>,
    pub ssh_port: u16,
    pub udp_port_range: MoshUdpPortRange,
    #[serde(default)]
    pub server_path: Option<String>,
    pub predict: MoshPredictMode,
    #[serde(default)]
    pub identity_file: Option<String>,
    #[serde(default)]
    pub proxy_jump: Option<String>,
    #[serde(default)]
    pub ssh_extra_options: Vec<String>,
    #[serde(default)]
    pub use_wsl: bool,
    #[serde(default)]
    pub wsl_distro: Option<String>,
    #[serde(default)]
    pub color_tag: Option<String>,
    #[serde(default)]
    pub env_tag: Option<String>,
    #[serde(default)]
    pub favorite: bool,
}

impl Default for MoshProfile {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            host: String::new(),
            username: None,
            ssh_port: 22,
            udp_port_range: MoshUdpPortRange::default(),
            server_path: None,
            predict: MoshPredictMode::Adaptive,
            identity_file: None,
            proxy_jump: None,
            ssh_extra_options: Vec::new(),
            use_wsl: false,
            wsl_distro: None,
            color_tag: None,
            env_tag: None,
            favorite: false,
        }
    }
}

impl MoshProfile {
    pub fn new(host: impl Into<String>) -> Self {
        let host = host.into();
        Self {
            name: host.clone(),
            host,
            ..Self::default()
        }
    }

    pub fn display_address(&self) -> String {
        let host = self.host.trim();
        let host_fmt = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        let user_prefix = self
            .username
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map_or_default(|u| format!("{u}@"));
        if self.ssh_port == 22 || self.ssh_port == 0 {
            format!("{user_prefix}{host_fmt}")
        } else {
            format!("{user_prefix}{host_fmt}:{}", self.ssh_port)
        }
    }

    pub fn display_name(&self) -> String {
        if self.name.trim().is_empty() {
            self.display_address()
        } else {
            self.name.trim().to_string()
        }
    }

    /// Converts this profile into a Core [`SessionTarget`] with `transport_id = "mosh"`.
    pub fn to_session_target(&self) -> SessionTarget {
        let mut target = SessionTarget::custom(SCHEME_MOSH, self.display_name(), self)
            .unwrap_or_else(|_| SessionTarget {
                transport_id: SCHEME_MOSH.to_string(),
                label: self.display_name(),
                subtitle: None,
                icon_path: None,
                color_tag: None,
                env_tag: None,
                payload: serde_json::Value::Null,
            });
        target.subtitle = Some(format!("mosh · {}", self.display_address()));
        target.icon_path = Some(IconName::Wifi.asset_path().to_string());
        target.color_tag.clone_from(&self.color_tag);
        target.env_tag.clone_from(&self.env_tag);
        target
    }

    /// Decodes a [`MoshProfile`] from [`SessionTarget`], supporting both structured JSON
    /// payloads and `mosh://...` URI strings.
    pub fn from_session_target(target: &SessionTarget) -> Result<Self, TransportError> {
        if let Ok(profile) = target.decode_payload::<Self>()
            && !profile.host.trim().is_empty()
        {
            return Ok(profile);
        }
        if let Some(uri) = target.payload.as_str() {
            return parse_mosh_uri(uri).map_err(TransportError::ConnectionFailed);
        }
        if let Some(uri) = target
            .payload
            .get("uri")
            .and_then(serde_json::Value::as_str)
        {
            return parse_mosh_uri(uri).map_err(TransportError::ConnectionFailed);
        }
        let fallback_uri = format!("mosh://{}", target.label.trim());
        parse_mosh_uri(&fallback_uri).map_err(TransportError::ConnectionFailed)
    }
}

/// Parses a `mosh://[user@]host[:ssh_port][?udp=60000:61000&predict=adaptive&server=...&identity=...&jump=...&wsl=Ubuntu]`
/// URI into a [`MoshProfile`].
pub fn parse_mosh_uri(raw: &str) -> Result<MoshProfile, String> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("mosh://")
        .or_else(|| trimmed.strip_prefix("MOSH://"))
        .ok_or_else(|| "Mosh URI must start with mosh://".to_string())?;

    let (authority_raw, query_part) = match rest.split_once('?') {
        Some((a, q)) => (a.trim().trim_end_matches('/'), Some(q)),
        None => (rest.trim().trim_end_matches('/'), None),
    };
    if authority_raw.is_empty() {
        return Err("missing host in mosh:// URI".to_string());
    }

    let (username, host_port) = match authority_raw.split_once('@') {
        Some((u, hp)) => {
            let u = percent_decode(u.trim());
            if u.is_empty() {
                return Err("empty username before '@' in mosh:// URI".to_string());
            }
            (Some(u), hp.trim())
        }
        None => (None, authority_raw),
    };

    let (host, ssh_port) = parse_host_and_port(host_port)?;
    let mut profile = MoshProfile {
        id: Uuid::new_v4().to_string(),
        name: String::new(),
        host,
        username,
        ssh_port,
        ..MoshProfile::default()
    };

    if let Some(query) = query_part {
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = match pair.split_once('=') {
                Some((k, v)) => (k.trim().to_ascii_lowercase(), percent_decode(v.trim())),
                None => (pair.trim().to_ascii_lowercase(), String::new()),
            };
            match k.as_str() {
                "udp" | "port" | "ports" if !v.is_empty() => {
                    profile.udp_port_range = MoshUdpPortRange::parse(&v)?;
                }
                "predict" if !v.is_empty() => {
                    profile.predict = MoshPredictMode::parse(&v)?;
                }
                "server" | "server_path" if !v.is_empty() => {
                    profile.server_path = Some(v);
                }
                "identity" | "identity_file" | "i" if !v.is_empty() => {
                    profile.identity_file = Some(v);
                }
                "jump" | "proxy_jump" | "j" if !v.is_empty() => {
                    profile.proxy_jump = Some(v);
                }
                "wsl" => {
                    profile.use_wsl = true;
                    if !v.is_empty() && !v.eq_ignore_ascii_case("true") && v != "1" {
                        profile.wsl_distro = Some(v);
                    }
                }
                "ssh_port" if !v.is_empty() => {
                    let p = v
                        .parse::<u16>()
                        .map_err(|_| format!("invalid ssh_port '{v}'"))?;
                    if p == 0 {
                        return Err("ssh_port must be between 1 and 65535".to_string());
                    }
                    profile.ssh_port = p;
                }
                _ => {}
            }
        }
    }

    profile.name = profile.display_address();
    Ok(profile)
}

/// Parses either a `mosh://...` URI or a pasted `mosh [user@]host` command for Quick Connect.
pub fn parse_mosh_quick_connect(raw: &str) -> Option<MoshProfile> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('>') {
        return None;
    }
    if trimmed.to_ascii_lowercase().starts_with("mosh://") {
        return parse_mosh_uri(trimmed).ok();
    }
    if let Some(rest) = trimmed
        .strip_prefix("mosh ")
        .or_else(|| trimmed.strip_prefix("MOSH "))
    {
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        let mut target: Option<&str> = None;
        let mut udp: Option<MoshUdpPortRange> = None;
        let mut predict: Option<MoshPredictMode> = None;
        let mut i = 0;
        while i < tokens.len() {
            let tok = tokens[i];
            if tok == "-p" {
                if let Some(val) = tokens.get(i + 1) {
                    udp = MoshUdpPortRange::parse(val).ok();
                }
                i += 2;
                continue;
            }
            if let Some(p_val) = tok.strip_prefix("--predict=") {
                predict = MoshPredictMode::parse(p_val).ok();
                i += 1;
                continue;
            }
            if !tok.starts_with('-') && target.is_none() {
                target = Some(tok);
            }
            i += 1;
        }
        let endpoint = target?;
        let mut profile = parse_mosh_uri(&format!("mosh://{endpoint}")).ok()?;
        if let Some(range) = udp {
            profile.udp_port_range = range;
        }
        if let Some(mode) = predict {
            profile.predict = mode;
        }
        return Some(profile);
    }
    None
}

fn parse_host_and_port(host_port: &str) -> Result<(String, u16), String> {
    if host_port.is_empty() {
        return Err("host must not be empty".to_string());
    }
    if let Some(rest) = host_port.strip_prefix('[') {
        let (ipv6, after) = rest
            .split_once(']')
            .ok_or_else(|| "unclosed IPv6 bracket in mosh:// URI".to_string())?;
        if ipv6.trim().is_empty() {
            return Err("empty IPv6 address in mosh:// URI".to_string());
        }
        let port = if let Some(p_str) = after.strip_prefix(':') {
            let parsed = p_str
                .parse::<u16>()
                .map_err(|_| format!("invalid SSH port '{p_str}'"))?;
            if parsed == 0 {
                return Err("SSH port must be between 1 and 65535".to_string());
            }
            parsed
        } else if after.is_empty() {
            22
        } else {
            return Err(format!(
                "unexpected trailing characters '{after}' after IPv6 host"
            ));
        };
        return Ok((ipv6.trim().to_string(), port));
    }

    if let Some((host, p_str)) = host_port.rsplit_once(':')
        && !host.contains(':')
    {
        if host.trim().is_empty() {
            return Err("empty hostname in mosh:// URI".to_string());
        }
        let port = p_str
            .parse::<u16>()
            .map_err(|_| format!("invalid SSH port '{p_str}'"))?;
        if port == 0 {
            return Err("SSH port must be between 1 and 65535".to_string());
        }
        return Ok((host.trim().to_string(), port));
    }

    Ok((host_port.trim().to_string(), 22))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Persisted TOML settings under `[plugins.settings."pawsh.mosh"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MoshPluginConfig {
    pub mosh_binary: String,
    pub default_predict: MoshPredictMode,
    pub default_udp_range: MoshUdpPortRange,
    #[serde(default)]
    pub default_server_path: Option<String>,
    /// On Windows, fall back to `wsl [-d <distro>] -- mosh ...` when native `mosh` is absent.
    pub use_wsl_fallback: bool,
    #[serde(default)]
    pub default_wsl_distro: Option<String>,
    /// Adaptive prediction activation RTT threshold in milliseconds.
    pub adaptive_prediction_threshold_ms: u32,
    /// Latency threshold above which unconfirmed speculative characters are underlined.
    pub adaptive_underline_threshold_ms: u32,
    pub profiles: Vec<MoshProfile>,
}

impl Default for MoshPluginConfig {
    fn default() -> Self {
        Self {
            mosh_binary: "mosh".to_string(),
            default_predict: MoshPredictMode::Adaptive,
            default_udp_range: MoshUdpPortRange::default(),
            default_server_path: None,
            use_wsl_fallback: cfg!(target_os = "windows"),
            default_wsl_distro: None,
            adaptive_prediction_threshold_ms: 30,
            adaptive_underline_threshold_ms: 80,
            profiles: Vec::new(),
        }
    }
}

impl MoshPluginConfig {
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .cloned()
            .and_then(|v| v.try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.normalize();
        cfg
    }

    pub fn normalize(&mut self) {
        if self.mosh_binary.trim().is_empty() {
            self.mosh_binary = "mosh".to_string();
        }
        if !self.default_udp_range.is_valid() {
            self.default_udp_range = MoshUdpPortRange::default();
        }
        self.adaptive_prediction_threshold_ms =
            self.adaptive_prediction_threshold_ms.clamp(5, 2000);
        self.adaptive_underline_threshold_ms = self
            .adaptive_underline_threshold_ms
            .clamp(self.adaptive_prediction_threshold_ms, 5000);
        for profile in &mut self.profiles {
            if profile.id.trim().is_empty() {
                profile.id = Uuid::new_v4().to_string();
            }
            if profile.ssh_port == 0 {
                profile.ssh_port = 22;
            }
            if !profile.udp_port_range.is_valid() {
                profile.udp_port_range = MoshUdpPortRange::default();
            }
        }
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mosh_uris_ipv6_and_query_params() {
        let p = parse_mosh_uri(
            "mosh://deploy@prod.example.com:2222?udp=60100:60200&predict=always&server=%2Fusr%2Flocal%2Fbin%2Fmosh-server&identity=%7E%2F.ssh%2Fid_ed25519&jump=bastion.corp",
        )
        .unwrap();
        assert_eq!(p.username.as_deref(), Some("deploy"));
        assert_eq!(p.host, "prod.example.com");
        assert_eq!(p.ssh_port, 2222);
        assert_eq!(p.udp_port_range.to_cli_arg(), "60100:60200");
        assert_eq!(p.predict, MoshPredictMode::Always);
        assert_eq!(p.server_path.as_deref(), Some("/usr/local/bin/mosh-server"));
        assert_eq!(p.identity_file.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(p.proxy_jump.as_deref(), Some("bastion.corp"));

        let st = p.to_session_target();
        assert_eq!(st.transport_id, "mosh");
        let decoded = MoshProfile::from_session_target(&st).unwrap();
        assert_eq!(decoded, p);

        let ipv6 = parse_mosh_uri("mosh://root@[2001:db8::1]:2200?udp=60005&wsl=Ubuntu").unwrap();
        assert_eq!(ipv6.host, "2001:db8::1");
        assert_eq!(ipv6.ssh_port, 2200);
        assert_eq!(ipv6.udp_port_range.to_cli_arg(), "60005");
        assert!(ipv6.use_wsl);
        assert_eq!(ipv6.wsl_distro.as_deref(), Some("Ubuntu"));
    }

    #[test]
    fn parses_mosh_cli_quick_connect_and_rejects_bad_inputs() {
        let p = parse_mosh_quick_connect("mosh --predict=never -p 60010:60020 alice@10.0.0.5")
            .expect("cli mosh parse");
        assert_eq!(p.username.as_deref(), Some("alice"));
        assert_eq!(p.host, "10.0.0.5");
        assert_eq!(p.predict, MoshPredictMode::Never);
        assert_eq!(p.udp_port_range.to_cli_arg(), "60010:60020");

        assert!(parse_mosh_uri("ssh://host").is_err());
        assert!(parse_mosh_uri("mosh://").is_err());
        assert!(parse_mosh_uri("mosh://@host").is_err());
        assert!(parse_mosh_uri("mosh://host:0").is_err());
        assert!(parse_mosh_uri("mosh://host?udp=61000:60000").is_err());
        assert!(parse_mosh_uri("mosh://host?predict=bogus").is_err());
    }

    #[test]
    fn config_roundtrips_through_toml() {
        let mut cfg = MoshPluginConfig::default();
        cfg.profiles.push(MoshProfile::new("dev.internal"));
        let val = cfg.to_toml();
        let reloaded = MoshPluginConfig::from_toml(Some(&val));
        assert_eq!(reloaded.profiles.len(), 1);
        assert_eq!(reloaded.profiles[0].host, "dev.internal");
    }
}
