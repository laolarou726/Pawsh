//! Telnet & Raw TCP connection profiles, URI parsing (`telnet://host:23`, `tcp://host:port`),
//! line-ending/local-echo policies, and persisted TOML configuration for `pawsh.telnet`.

use pawsh_core::{SessionTarget, TransportError};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Transport scheme identifier for RFC 854 Telnet sessions (`telnet://host[:23]`).
pub const TELNET_TRANSPORT_ID: &str = "telnet";

/// Transport scheme identifier for Raw TCP byte-stream sessions (`tcp://host:port`).
pub const TCP_TRANSPORT_ID: &str = "tcp";

/// Standard Telnet TCP port.
pub const DEFAULT_TELNET_PORT: u16 = 23;

/// Default terminal type reported during RFC 1091 TTYPE subnegotiation.
pub const DEFAULT_TERM_TYPE: &str = "xterm-256color";

/// Default TCP connection timeout in seconds.
pub const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 10;

/// Default Telnet `IAC NOP` keepalive interval in seconds (`0` disables keepalive).
pub const DEFAULT_KEEPALIVE_SECS: u64 = 30;

/// Transport protocol mode handled by `pawsh.telnet`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportMode {
    /// RFC 854 Telnet protocol with IAC negotiation (NAWS, TTYPE, SGA, ECHO, BINARY).
    #[default]
    Telnet,
    /// Raw bidirectional TCP stream with zero IAC filtering and optional Hex View / Hex Send.
    RawTcp,
}

impl TransportMode {
    #[inline]
    pub const fn scheme(self) -> &'static str {
        match self {
            Self::Telnet => TELNET_TRANSPORT_ID,
            Self::RawTcp => TCP_TRANSPORT_ID,
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Telnet => 0,
            Self::RawTcp => 1,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        if idx == 1 { Self::RawTcp } else { Self::Telnet }
    }
}

/// Local echo behavior for Telnet and Raw TCP sessions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalEchoMode {
    /// Follow RFC 857 Telnet negotiation in Telnet mode (echo locally unless server says `WILL ECHO`);
    /// enabled by default in Raw TCP text mode.
    #[default]
    Auto,
    /// Always echo outgoing keystrokes locally.
    On,
    /// Never echo outgoing keystrokes locally.
    Off,
}

impl LocalEchoMode {
    pub const ALL: [Self; 3] = [Self::Auto, Self::On, Self::Off];

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Auto => 0,
            Self::On => 1,
            Self::Off => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::On,
            2 => Self::Off,
            _ => Self::Auto,
        }
    }

    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::Auto => Self::On,
            Self::On => Self::Off,
            Self::Off => Self::Auto,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "on" | "1" | "true" | "yes" => Some(Self::On),
            "off" | "0" | "false" | "no" => Some(Self::Off),
            _ => None,
        }
    }

    /// Resolves whether local echo should be active given protocol mode and negotiated `remote_echo`.
    #[inline]
    pub const fn is_effective(self, mode: TransportMode, remote_echo: bool) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::Auto => match mode {
                TransportMode::Telnet => !remote_echo,
                TransportMode::RawTcp => true,
            },
        }
    }
}

/// Outgoing Enter (`\r`) line-ending policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    /// NVT standard `\r\n` (recommended for Telnet, HTTP, SMTP, Redis).
    #[default]
    CrLf,
    /// Bare `\r` (some legacy switches/routers/embedded consoles).
    Cr,
    /// Bare `\n` (Unix daemons).
    Lf,
}

impl LineEnding {
    pub const ALL: [Self; 3] = [Self::CrLf, Self::Cr, Self::Lf];

    #[inline]
    pub const fn label(self) -> &'static str {
        match self {
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
            Self::Lf => "LF",
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::CrLf => 0,
            Self::Cr => 1,
            Self::Lf => 2,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Cr,
            2 => Self::Lf,
            _ => Self::CrLf,
        }
    }

    #[inline]
    pub const fn next(self) -> Self {
        match self {
            Self::CrLf => Self::Cr,
            Self::Cr => Self::Lf,
            Self::Lf => Self::CrLf,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "crlf" | "rn" => Some(Self::CrLf),
            "cr" | "r" => Some(Self::Cr),
            "lf" | "n" => Some(Self::Lf),
            _ => None,
        }
    }

    /// Translates outgoing terminal bytes according to this line-ending policy.
    pub fn transform_outgoing(self, data: &[u8]) -> Vec<u8> {
        match self {
            Self::Cr => data.to_vec(),
            Self::CrLf => {
                let mut out = Vec::with_capacity(data.len() + 4);
                let mut i = 0;
                while i < data.len() {
                    if data[i] == b'\r' {
                        out.push(b'\r');
                        out.push(b'\n');
                        if data.get(i + 1) == Some(&b'\n') {
                            i += 2;
                        } else {
                            i += 1;
                        }
                    } else {
                        out.push(data[i]);
                        i += 1;
                    }
                }
                out
            }
            Self::Lf => {
                let mut out = Vec::with_capacity(data.len());
                let mut i = 0;
                while i < data.len() {
                    if data[i] == b'\r' {
                        out.push(b'\n');
                        if data.get(i + 1) == Some(&b'\n') {
                            i += 2;
                        } else {
                            i += 1;
                        }
                    } else {
                        out.push(data[i]);
                        i += 1;
                    }
                }
                out
            }
        }
    }
}

/// Complete saved or ad-hoc Telnet / Raw TCP connection profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelnetProfile {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub mode: TransportMode,
    pub term_type: String,
    pub local_echo: LocalEchoMode,
    pub line_ending: LineEnding,
    pub hex_view: bool,
    pub connect_timeout_secs: u64,
    pub keepalive_secs: u64,
    pub favorite: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_tag: Option<String>,
}

impl Default for TelnetProfile {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            host: String::new(),
            port: DEFAULT_TELNET_PORT,
            mode: TransportMode::Telnet,
            term_type: DEFAULT_TERM_TYPE.to_string(),
            local_echo: LocalEchoMode::Auto,
            line_ending: LineEnding::CrLf,
            hex_view: false,
            connect_timeout_secs: DEFAULT_CONNECT_TIMEOUT_SECS,
            keepalive_secs: DEFAULT_KEEPALIVE_SECS,
            favorite: false,
            color_tag: None,
        }
    }
}

impl TelnetProfile {
    pub fn telnet(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into().trim().to_string(),
            port,
            mode: TransportMode::Telnet,
            ..Self::default()
        }
    }

    pub fn raw_tcp(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into().trim().to_string(),
            port,
            mode: TransportMode::RawTcp,
            keepalive_secs: 0,
            ..Self::default()
        }
    }

    /// Formats `host:port` (bracketing bare IPv6 addresses).
    pub fn endpoint_string(&self) -> String {
        let host = self.host.trim();
        if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{}", self.port)
        } else {
            format!("{host}:{}", self.port)
        }
    }

    pub fn display_name(&self) -> String {
        let trimmed = self.name.trim();
        if trimmed.is_empty() {
            self.endpoint_string()
        } else {
            trimmed.to_string()
        }
    }

    pub fn display_subtitle(&self) -> String {
        match self.mode {
            TransportMode::Telnet => format!("telnet://{}", self.endpoint_string()),
            TransportMode::RawTcp => format!("tcp://{}", self.endpoint_string()),
        }
    }

    pub fn validate(&self) -> Result<(), TelnetConfigError> {
        let host = self.host.trim();
        if host.is_empty() {
            return Err(TelnetConfigError::EmptyHost);
        }
        if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(TelnetConfigError::InvalidHost(host.to_string()));
        }
        if self.port == 0 {
            return Err(TelnetConfigError::InvalidPort);
        }
        Ok(())
    }

    /// Encodes this profile into a [`SessionTarget`] matching either `"telnet"` or `"tcp"`.
    pub fn to_session_target(&self) -> SessionTarget {
        let scheme = self.mode.scheme();
        let mut target =
            SessionTarget::custom(scheme, self.display_name(), self).unwrap_or_else(|_| {
                SessionTarget {
                    transport_id: scheme.to_string(),
                    label: self.display_name(),
                    subtitle: None,
                    icon_path: None,
                    color_tag: None,
                    env_tag: None,
                    payload: serde_json::Value::Null,
                }
            });
        target.subtitle = Some(self.display_subtitle());
        target.icon_path = Some(crate::ICON_TELNET_PATH.to_string());
        target.color_tag.clone_from(&self.color_tag);
        target
    }

    /// Decodes a [`TelnetProfile`] from a [`SessionTarget`] for `"telnet"` or `"tcp"`.
    pub fn from_session_target(
        target: &SessionTarget,
        expected_mode: TransportMode,
    ) -> Result<Self, TransportError> {
        let expected_scheme = expected_mode.scheme();
        if target.transport_id != expected_scheme {
            return Err(TransportError::Other(format!(
                "expected transport_id '{expected_scheme}', got '{}'",
                target.transport_id
            )));
        }

        if let Some(uri) = target.payload.as_str() {
            let mut parsed = parse_telnet_or_tcp_uri(uri)
                .map_err(|err| TransportError::Other(format!("invalid URI: {err}")))?;
            parsed.mode = expected_mode;
            return Ok(parsed);
        }

        if let Some(uri) = target
            .payload
            .as_object()
            .and_then(|obj| obj.get("uri"))
            .and_then(serde_json::Value::as_str)
        {
            let mut parsed = parse_telnet_or_tcp_uri(uri)
                .map_err(|err| TransportError::Other(format!("invalid URI: {err}")))?;
            parsed.mode = expected_mode;
            return Ok(parsed);
        }

        let mut profile: Self = target
            .decode_payload()
            .map_err(|err| TransportError::Other(format!("invalid telnet/tcp payload: {err}")))?;
        profile.mode = expected_mode;
        if profile.term_type.trim().is_empty() {
            profile.term_type = DEFAULT_TERM_TYPE.to_string();
        }
        profile
            .validate()
            .map_err(|err| TransportError::Other(err.to_string()))?;
        Ok(profile)
    }
}

/// Errors produced when parsing or validating Telnet / Raw TCP URIs and profiles.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum TelnetConfigError {
    #[error("hostname or IP address is required")]
    EmptyHost,
    #[error("invalid hostname '{0}'")]
    InvalidHost(String),
    #[error("port must be between 1 and 65535")]
    InvalidPort,
    #[error("raw TCP target requires an explicit port (e.g. tcp://127.0.0.1:6379)")]
    MissingTcpPort,
    #[error("invalid query parameter '{key}={value}'")]
    InvalidQueryParam { key: String, value: String },
    #[error("unrecognized telnet/tcp target '{0}'")]
    InvalidUri(String),
}

/// Parses a `telnet://`, `tcp://`, or CLI shorthand (`telnet host [port]`, `tcp host port`,
/// `nc host port`) into a validated [`TelnetProfile`].
pub fn parse_telnet_or_tcp_uri(raw: &str) -> Result<TelnetProfile, TelnetConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(TelnetConfigError::EmptyHost);
    }

    // 1. URI schemes: `telnet://...` or `tcp://...`
    if let Some((mode, rest)) = strip_uri_scheme(trimmed) {
        let (authority, query) = match rest.split_once('?') {
            Some((a, q)) => (a.trim_end_matches('/'), Some(q)),
            None => (rest.trim_end_matches('/'), None),
        };
        let (host, parsed_port) = split_host_port(authority)?;
        let port = match (mode, parsed_port) {
            (TransportMode::Telnet | TransportMode::RawTcp, Some(p)) => p,
            (TransportMode::Telnet, None) => DEFAULT_TELNET_PORT,
            (TransportMode::RawTcp, None) => return Err(TelnetConfigError::MissingTcpPort),
        };
        let mut profile = match mode {
            TransportMode::Telnet => TelnetProfile::telnet(host, port),
            TransportMode::RawTcp => TelnetProfile::raw_tcp(host, port),
        };
        if let Some(q) = query {
            apply_query_params(&mut profile, q)?;
        }
        profile.validate()?;
        return Ok(profile);
    }

    // 2. CLI shorthands: `telnet host [port]`, `tcp host port`, `nc host port`
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.len() >= 2 {
        let cmd = tokens[0].to_ascii_lowercase();
        if cmd == "telnet" {
            let (host, port_opt) = if tokens.len() >= 3 {
                let p = tokens[2]
                    .parse::<u16>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or(TelnetConfigError::InvalidPort)?;
                (tokens[1].to_string(), Some(p))
            } else {
                split_host_port(tokens[1])?
            };
            let profile = TelnetProfile::telnet(host, port_opt.unwrap_or(DEFAULT_TELNET_PORT));
            profile.validate()?;
            return Ok(profile);
        }
        if cmd == "tcp" || cmd == "nc" || cmd == "netcat" {
            let (host, port_opt) = if tokens.len() >= 3 {
                let p = tokens[2]
                    .parse::<u16>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or(TelnetConfigError::InvalidPort)?;
                (tokens[1].to_string(), Some(p))
            } else {
                split_host_port(tokens[1])?
            };
            let port = port_opt.ok_or(TelnetConfigError::MissingTcpPort)?;
            let profile = TelnetProfile::raw_tcp(host, port);
            profile.validate()?;
            return Ok(profile);
        }
    }

    Err(TelnetConfigError::InvalidUri(trimmed.to_string()))
}

fn strip_uri_scheme(raw: &str) -> Option<(TransportMode, &str)> {
    if let Some(prefix) = raw.get(..9)
        && prefix.eq_ignore_ascii_case("telnet://")
    {
        return Some((TransportMode::Telnet, &raw[9..]));
    }
    if let Some(prefix) = raw.get(..6)
        && prefix.eq_ignore_ascii_case("tcp://")
    {
        return Some((TransportMode::RawTcp, &raw[6..]));
    }
    None
}

fn split_host_port(authority: &str) -> Result<(String, Option<u16>), TelnetConfigError> {
    let trimmed = authority.trim();
    if trimmed.is_empty() {
        return Err(TelnetConfigError::EmptyHost);
    }

    if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((ipv6, after)) = rest.split_once(']') else {
            return Err(TelnetConfigError::InvalidHost(trimmed.to_string()));
        };
        if ipv6.is_empty() {
            return Err(TelnetConfigError::EmptyHost);
        }
        if after.is_empty() {
            return Ok((ipv6.to_string(), None));
        }
        let port_str = after
            .strip_prefix(':')
            .ok_or_else(|| TelnetConfigError::InvalidHost(trimmed.to_string()))?;
        let port = port_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or(TelnetConfigError::InvalidPort)?;
        return Ok((ipv6.to_string(), Some(port)));
    }

    if let Some((h, p_str)) = trimmed.rsplit_once(':')
        && !h.contains(':')
    {
        if h.is_empty() {
            return Err(TelnetConfigError::EmptyHost);
        }
        let port = p_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or(TelnetConfigError::InvalidPort)?;
        return Ok((h.to_string(), Some(port)));
    }

    Ok((trimmed.to_string(), None))
}

fn apply_query_params(profile: &mut TelnetProfile, query: &str) -> Result<(), TelnetConfigError> {
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, "1"));
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        match key.as_str() {
            "term" | "ttype" | "term_type" => {
                if !val.is_empty() {
                    profile.term_type = val.to_string();
                }
            }
            "echo" | "local_echo" => {
                profile.local_echo = LocalEchoMode::parse(val).ok_or_else(|| {
                    TelnetConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    }
                })?;
            }
            "eol" | "line_ending" => {
                profile.line_ending =
                    LineEnding::parse(val).ok_or_else(|| TelnetConfigError::InvalidQueryParam {
                        key: key.clone(),
                        value: val.to_string(),
                    })?;
            }
            "hex" | "hex_view" => {
                profile.hex_view = matches!(
                    val.to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                );
            }
            "timeout" | "connect_timeout" => {
                let secs =
                    val.parse::<u64>()
                        .map_err(|_| TelnetConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        })?;
                profile.connect_timeout_secs = secs.clamp(1, 300);
            }
            "keepalive" => {
                let secs =
                    val.parse::<u64>()
                        .map_err(|_| TelnetConfigError::InvalidQueryParam {
                            key: key.clone(),
                            value: val.to_string(),
                        })?;
                profile.keepalive_secs = secs.min(3600);
            }
            "name" if !val.is_empty() => {
                profile.name = val.to_string();
            }
            _ => {}
        }
    }
    Ok(())
}

/// Persisted TOML settings stored under `[plugins.settings."pawsh.telnet"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TelnetPluginConfig {
    pub default_term_type: String,
    pub default_local_echo: LocalEchoMode,
    pub default_line_ending: LineEnding,
    pub default_connect_timeout_secs: u64,
    pub default_keepalive_secs: u64,
    pub hosts: Vec<TelnetProfile>,
}

impl Default for TelnetPluginConfig {
    fn default() -> Self {
        Self {
            default_term_type: DEFAULT_TERM_TYPE.to_string(),
            default_local_echo: LocalEchoMode::Auto,
            default_line_ending: LineEnding::CrLf,
            default_connect_timeout_secs: DEFAULT_CONNECT_TIMEOUT_SECS,
            default_keepalive_secs: DEFAULT_KEEPALIVE_SECS,
            hosts: Vec::new(),
        }
    }
}

impl TelnetPluginConfig {
    pub fn from_toml_value(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .cloned()
            .and_then(|v| v.try_into::<Self>().ok())
            .unwrap_or_default();
        if cfg.default_term_type.trim().is_empty() {
            cfg.default_term_type = DEFAULT_TERM_TYPE.to_string();
        }
        cfg.default_connect_timeout_secs = cfg.default_connect_timeout_secs.clamp(1, 300);
        cfg.default_keepalive_secs = cfg.default_keepalive_secs.min(3600);
        cfg
    }

    pub fn to_toml_value(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_telnet_and_raw_tcp_uris_and_shorthands() {
        let t1 = parse_telnet_or_tcp_uri("telnet://192.168.1.1").unwrap();
        assert_eq!(t1.mode, TransportMode::Telnet);
        assert_eq!(t1.host, "192.168.1.1");
        assert_eq!(t1.port, 23);

        let t2 = parse_telnet_or_tcp_uri(
            "telnet://[::1]:2323?term=vt100&echo=on&eol=cr&timeout=15&keepalive=60",
        )
        .unwrap();
        assert_eq!(t2.host, "::1");
        assert_eq!(t2.port, 2323);
        assert_eq!(t2.term_type, "vt100");
        assert_eq!(t2.local_echo, LocalEchoMode::On);
        assert_eq!(t2.line_ending, LineEnding::Cr);
        assert_eq!(t2.connect_timeout_secs, 15);
        assert_eq!(t2.keepalive_secs, 60);

        let tcp = parse_telnet_or_tcp_uri("tcp://127.0.0.1:6379?hex=1&eol=crlf").unwrap();
        assert_eq!(tcp.mode, TransportMode::RawTcp);
        assert_eq!(tcp.host, "127.0.0.1");
        assert_eq!(tcp.port, 6379);
        assert!(tcp.hex_view);

        let cli_t = parse_telnet_or_tcp_uri("telnet core-sw.lan 2300").unwrap();
        assert_eq!(cli_t.mode, TransportMode::Telnet);
        assert_eq!(cli_t.host, "core-sw.lan");
        assert_eq!(cli_t.port, 2300);

        let cli_nc = parse_telnet_or_tcp_uri("nc 127.0.0.1 8080").unwrap();
        assert_eq!(cli_nc.mode, TransportMode::RawTcp);
        assert_eq!(cli_nc.host, "127.0.0.1");
        assert_eq!(cli_nc.port, 8080);
    }

    #[test]
    fn rejects_invalid_uris_and_missing_tcp_port() {
        assert!(matches!(
            parse_telnet_or_tcp_uri("tcp://127.0.0.1"),
            Err(TelnetConfigError::MissingTcpPort)
        ));
        assert!(matches!(
            parse_telnet_or_tcp_uri("telnet://host:0"),
            Err(TelnetConfigError::InvalidPort)
        ));
        assert!(matches!(
            parse_telnet_or_tcp_uri("ssh://host"),
            Err(TelnetConfigError::InvalidUri(_))
        ));
    }

    #[test]
    fn session_target_and_toml_config_roundtrip() {
        let mut prof = TelnetProfile::raw_tcp("10.0.0.5", 6379);
        prof.name = "Redis Debug".to_string();
        prof.hex_view = true;
        let target = prof.to_session_target();
        assert_eq!(target.transport_id, "tcp");
        let restored = TelnetProfile::from_session_target(&target, TransportMode::RawTcp).unwrap();
        assert_eq!(restored, prof);

        let cfg = TelnetPluginConfig {
            default_term_type: "vt220".to_string(),
            hosts: vec![prof],
            ..TelnetPluginConfig::default()
        };
        let val = cfg.to_toml_value();
        assert_eq!(TelnetPluginConfig::from_toml_value(Some(&val)), cfg);
    }
}
