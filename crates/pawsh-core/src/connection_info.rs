//! Transport-agnostic connection technical information & security classification.
//!
//! Transports (SSH, RDP, VNC/VNCS, Mosh, Telnet/Raw TCP, Serial, Containers, Mux, and Local PTY)
//! emit [`SessionConnectionInfo`] over [`crate::SessionControlEvent::PluginEvent`] using
//! [`SESSION_EVENT_CONNECTION_INFO`] so `pawsh.status_bar` can display a unified, configurable
//! status-bar pill and click-to-inspect technical details popover without coupling to any
//! protocol crate.

use crate::id::SessionId;
use crate::session::TransportPluginEvent;
use serde::{Deserialize, Serialize};

/// Standard [`TransportPluginEvent::kind`] carrying a [`SessionConnectionInfo`] snapshot.
pub const SESSION_EVENT_CONNECTION_INFO: &str = "core.connection_info";

/// Overall security rating derived from the active connection's transport and crypto parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConnectionSecurityLevel {
    /// Hybrid post-quantum key exchange (`mlkem*` / `sntrup761x25519*`) with strong modern crypto.
    PostQuantum,
    /// Modern strong encryption and authentication (modern SSH, TLS 1.2/1.3 AEAD, Mosh OCB3, etc.).
    Modern,
    /// Deprecated or weak cryptography (SSH SHA-1/CBC, Standard RDP RC4, TLS 1.0/1.1, non-TLS VNC auth).
    Legacy,
    /// Unencrypted network transport (Telnet, Raw TCP, unencrypted VNC, plaintext SSH `none`/`clear`).
    Insecure,
    /// Local OS/hardware link (Local PTY, Serial UART, local Docker/Podman socket, local tmux/mux).
    Local,
}

impl ConnectionSecurityLevel {
    /// Canonical English label used in plain-text clipboard summaries.
    pub const fn as_label(self) -> &'static str {
        match self {
            Self::PostQuantum => "Post-Quantum",
            Self::Modern => "Modern",
            Self::Legacy => "Legacy",
            Self::Insecure => "Unencrypted",
            Self::Local => "Local",
        }
    }
}

/// Specific cryptographic or transport weakness detected for a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConnectionSecurityWarning {
    WeakKex,
    WeakCipher,
    WeakMac,
    WeakHostKey,
    PlaintextTransport,
    NoKeyExchange,
    NoMac,
    LegacyProtocol,
}

/// Typed key identifier for rows inside the connection technical info details popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConnectionDetailKind {
    Protocol,
    Endpoint,
    Transport,
    ServerVersion,
    KeyExchange,
    Cipher,
    Mac,
    HostKey,
    Compression,
    StrictKex,
    Rekeys,
    TlsVersion,
    TlsCipher,
    AuthScheme,
    Codec,
    Resolution,
    Tunnel,
    Gateway,
    Port,
    BaudRate,
    Framing,
    FlowControl,
    UdpPort,
    Prediction,
    Options,
    LineEnding,
    LocalEcho,
    Runtime,
    Target,
    Namespace,
    Shell,
    Term,
    Encoding,
    SessionName,
}

impl ConnectionDetailKind {
    /// Canonical English label used in plain-text clipboard summaries.
    pub const fn english_label(self) -> &'static str {
        match self {
            Self::Protocol => "Protocol",
            Self::Endpoint => "Endpoint",
            Self::Transport => "Transport",
            Self::ServerVersion => "Server",
            Self::KeyExchange => "Key Exchange",
            Self::Cipher => "Encryption",
            Self::Mac => "Integrity (MAC)",
            Self::HostKey => "Host Key",
            Self::Compression => "Compression",
            Self::StrictKex => "Strict KEX",
            Self::Rekeys => "Rekeys",
            Self::TlsVersion => "TLS Version",
            Self::TlsCipher => "TLS Cipher",
            Self::AuthScheme => "Auth / Security",
            Self::Codec => "Codec",
            Self::Resolution => "Resolution",
            Self::Tunnel => "Tunnel",
            Self::Gateway => "Gateway",
            Self::Port => "Port",
            Self::BaudRate => "Baud Rate",
            Self::Framing => "Framing",
            Self::FlowControl => "Flow Control",
            Self::UdpPort => "UDP Port",
            Self::Prediction => "Prediction",
            Self::Options => "Options",
            Self::LineEnding => "Line Ending",
            Self::LocalEcho => "Local Echo",
            Self::Runtime => "Runtime",
            Self::Target => "Target",
            Self::Namespace => "Namespace",
            Self::Shell => "Shell",
            Self::Term => "TERM",
            Self::Encoding => "Encoding",
            Self::SessionName => "Session",
        }
    }
}

/// Single key/value technical metadata row displayed in the details popover and clipboard summary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionTechDetail {
    pub kind: ConnectionDetailKind,
    pub value: String,
    pub monospace: bool,
}

impl ConnectionTechDetail {
    /// Creates a monospace technical detail row (suitable for algorithms, endpoints, identifiers).
    pub fn mono(kind: ConnectionDetailKind, value: impl Into<String>) -> Self {
        Self {
            kind,
            value: value.into(),
            monospace: true,
        }
    }

    /// Creates a proportional-font technical detail row (suitable for localized status values).
    pub fn text(kind: ConnectionDetailKind, value: impl Into<String>) -> Self {
        Self {
            kind,
            value: value.into(),
            monospace: false,
        }
    }
}

/// Unified snapshot of negotiated protocol, cryptographic, and transport metadata for any session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionConnectionInfo {
    /// Display protocol name (e.g. `"SSH"`, `"RDP"`, `"VNC"`, `"VNCS"`, `"Mosh"`, `"Telnet"`,
    /// `"Raw TCP"`, `"Serial"`, `"Docker"`, `"Podman"`, `"Kubernetes"`, `"tmux -CC"`, `"Local"`).
    pub protocol: String,
    /// Human-readable endpoint (e.g. `ops@prod:22`, `10.0.0.1:3389`, `/dev/ttyUSB0`, `zsh`).
    pub endpoint: String,
    /// Derived security rating controlling badge/pill tone and icon.
    pub security_level: ConnectionSecurityLevel,
    /// Primary handshake / KEX / transport field surfaced when `show_kex` is enabled.
    pub key_exchange: Option<String>,
    /// Primary encryption cipher / mode field surfaced when `show_cipher` is enabled.
    pub cipher: Option<String>,
    /// Integrity / MAC algorithm surfaced when `show_mac` is enabled (`None` for AEAD).
    pub mac: Option<String>,
    /// `true` when the active cipher provides integrated AEAD authentication (displays `"AEAD"`
    /// when `show_mac` is enabled and `mac` is `None`).
    pub is_aead: bool,
    /// Host key / certificate / identity algorithm surfaced when `show_host_key` is enabled.
    pub host_key: Option<String>,
    /// Specific cryptographic or transport warnings shown in the popover banner.
    pub warnings: Vec<ConnectionSecurityWarning>,
    /// Ordered technical specification rows displayed in the details popover and clipboard copy.
    pub details: Vec<ConnectionTechDetail>,
}

impl SessionConnectionInfo {
    /// Wraps this metadata snapshot into a transport-agnostic [`TransportPluginEvent`].
    pub fn into_plugin_event(
        self,
        transport_id: impl Into<String>,
        session_id: SessionId,
    ) -> TransportPluginEvent {
        TransportPluginEvent::new(
            transport_id,
            session_id,
            SESSION_EVENT_CONNECTION_INFO,
            self,
        )
    }

    /// Extracts a [`SessionConnectionInfo`] from an opaque [`TransportPluginEvent`].
    pub fn from_plugin_event(event: &TransportPluginEvent) -> Option<Self> {
        if event.kind != SESSION_EVENT_CONNECTION_INFO {
            return None;
        }
        event.downcast_ref::<Self>().cloned()
    }

    /// Shortens verbose SSH and rustls TLS algorithm identifiers for compact status-bar display.
    ///
    /// Directional `"a / b"` strings are shortened independently on each side.
    pub fn compact_algorithm_name(name: &str) -> String {
        if name.contains(" / ") {
            return name
                .split(" / ")
                .map(Self::compact_single_algorithm_name)
                .collect::<Vec<_>>()
                .join(" / ");
        }
        Self::compact_single_algorithm_name(name)
    }

    fn compact_single_algorithm_name(name: &str) -> String {
        let lower = name.to_ascii_lowercase();
        let ssh_mapped = match lower.as_str() {
            "mlkem768x25519-sha256" => Some("mlkem768x25519"),
            "mlkem768nistp256-sha256" => Some("mlkem768p256"),
            "mlkem1024nistp384-sha384" => Some("mlkem1024p384"),
            "sntrup761x25519-sha512@openssh.com" | "sntrup761x25519-sha512" => {
                Some("sntrup761x25519")
            }
            "curve25519-sha256" | "curve25519-sha256@libssh.org" => Some("curve25519"),
            "diffie-hellman-group-exchange-sha256" => Some("dh-gex-sha256"),
            "diffie-hellman-group-exchange-sha1" => Some("dh-gex-sha1"),
            "diffie-hellman-group1-sha1" => Some("dh-g1-sha1"),
            "diffie-hellman-group14-sha1" => Some("dh-g14-sha1"),
            "diffie-hellman-group14-sha256" => Some("dh-g14-sha256"),
            "diffie-hellman-group15-sha512" => Some("dh-g15-sha512"),
            "diffie-hellman-group16-sha512" => Some("dh-g16-sha512"),
            "diffie-hellman-group17-sha512" => Some("dh-g17-sha512"),
            "diffie-hellman-group18-sha512" => Some("dh-g18-sha512"),
            "ecdh-sha2-nistp256" => Some("ecdh-p256"),
            "ecdh-sha2-nistp384" => Some("ecdh-p384"),
            "ecdh-sha2-nistp521" => Some("ecdh-p521"),
            "ssh-ed25519" => Some("ed25519"),
            "ssh-ed25519-cert-v01@openssh.com" => Some("ed25519-cert"),
            "ecdsa-sha2-nistp256" => Some("ecdsa-p256"),
            "ecdsa-sha2-nistp384" => Some("ecdsa-p384"),
            "ecdsa-sha2-nistp521" => Some("ecdsa-p521"),
            _ => None,
        };
        if let Some(short) = ssh_mapped {
            return short.to_string();
        }

        let upper = name.to_ascii_uppercase();
        let tls_mapped = match upper.as_str() {
            "TLSV1_3" => Some("TLS 1.3"),
            "TLSV1_2" => Some("TLS 1.2"),
            "TLSV1_1" => Some("TLS 1.1"),
            "TLSV1_0" => Some("TLS 1.0"),
            "TLS13_AES_256_GCM_SHA384" => Some("AES-256-GCM"),
            "TLS13_AES_128_GCM_SHA256" => Some("AES-128-GCM"),
            "TLS13_CHACHA20_POLY1305_SHA256" => Some("CHACHA20-POLY1305"),
            "TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384" => Some("ECDHE-RSA-AES256-GCM"),
            "TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384" => Some("ECDHE-ECDSA-AES256-GCM"),
            "TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256" => Some("ECDHE-RSA-AES128-GCM"),
            "TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256" => Some("ECDHE-ECDSA-AES128-GCM"),
            "TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256" => Some("ECDHE-RSA-CHACHA20"),
            "TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256" => Some("ECDHE-ECDSA-CHACHA20"),
            _ => None,
        };
        if let Some(short) = tls_mapped {
            return short.to_string();
        }

        if let Some(stripped) = name
            .strip_suffix("@openssh.com")
            .or_else(|| name.strip_suffix("@libssh.org"))
        {
            return stripped.to_string();
        }

        if upper.starts_with("TLS_") && upper.contains("_WITH_") {
            return name
                .trim_start_matches("TLS_")
                .replace("_WITH_", "-")
                .replace('_', "-");
        }

        name.to_string()
    }

    /// Normalizes a rustls `ProtocolVersion` debug string (e.g. `"TLSv1_3"`) for display.
    pub fn format_tls_version(raw: &str) -> String {
        match raw {
            "TLSv1_3" => "TLS 1.3".to_string(),
            "TLSv1_2" => "TLS 1.2".to_string(),
            "TLSv1_1" => "TLS 1.1".to_string(),
            "TLSv1_0" => "TLS 1.0".to_string(),
            other => other.to_string(),
        }
    }

    /// Returns `true` when a TLS cipher suite name denotes an AEAD cipher (GCM or ChaCha20-Poly1305).
    pub fn is_aead_tls_cipher(cipher: &str) -> bool {
        let upper = cipher.to_ascii_uppercase();
        upper.contains("GCM") || upper.contains("POLY1305")
    }

    /// Classifies the security level and warnings of a negotiated TLS session.
    pub fn classify_tls_security(
        tls_version: Option<&str>,
        tls_cipher: Option<&str>,
    ) -> (ConnectionSecurityLevel, Vec<ConnectionSecurityWarning>) {
        let mut warnings = Vec::new();
        let mut insecure = false;
        let mut legacy = false;

        if let Some(ver) = tls_version {
            let v = ver.to_ascii_lowercase();
            if v.contains("1_0")
                || v.contains("1.0")
                || v.contains("1_1")
                || v.contains("1.1")
                || v.contains("ssl")
            {
                legacy = true;
                if !warnings.contains(&ConnectionSecurityWarning::LegacyProtocol) {
                    warnings.push(ConnectionSecurityWarning::LegacyProtocol);
                }
            }
        }

        if let Some(cipher) = tls_cipher {
            let c = cipher.to_ascii_uppercase();
            if c.contains("NULL") {
                insecure = true;
                if !warnings.contains(&ConnectionSecurityWarning::PlaintextTransport) {
                    warnings.push(ConnectionSecurityWarning::PlaintextTransport);
                }
            } else if c.contains("CBC")
                || c.contains("3DES")
                || c.contains("RC4")
                || c.ends_with("_SHA")
                || c.contains("SHA1")
            {
                legacy = true;
                if !warnings.contains(&ConnectionSecurityWarning::WeakCipher) {
                    warnings.push(ConnectionSecurityWarning::WeakCipher);
                }
            }
        }

        let level = if insecure {
            ConnectionSecurityLevel::Insecure
        } else if legacy {
            ConnectionSecurityLevel::Legacy
        } else {
            ConnectionSecurityLevel::Modern
        };
        (level, warnings)
    }

    /// Formats a clean multi-line plain-text summary suitable for copying to the clipboard.
    pub fn format_clipboard_summary(&self) -> String {
        let mut lines = Vec::with_capacity(self.details.len() + 3);
        let has_protocol = self
            .details
            .iter()
            .any(|d| d.kind == ConnectionDetailKind::Protocol);
        let has_endpoint = self
            .details
            .iter()
            .any(|d| d.kind == ConnectionDetailKind::Endpoint);
        if !has_protocol {
            lines.push(format!("Protocol: {}", self.protocol));
        }
        if !has_endpoint && !self.endpoint.is_empty() {
            lines.push(format!("Endpoint: {}", self.endpoint));
        }
        lines.push(format!("Security: {}", self.security_level.as_label()));
        for detail in &self.details {
            lines.push(format!("{}: {}", detail.kind.english_label(), detail.value));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_event_roundtrips_session_connection_info() {
        let sid = SessionId::new();
        let info = SessionConnectionInfo {
            protocol: "SSH".to_string(),
            endpoint: "ops@prod:22".to_string(),
            security_level: ConnectionSecurityLevel::PostQuantum,
            key_exchange: Some("mlkem768x25519-sha256".to_string()),
            cipher: Some("chacha20-poly1305@openssh.com".to_string()),
            mac: None,
            is_aead: true,
            host_key: Some("ssh-ed25519".to_string()),
            warnings: Vec::new(),
            details: vec![
                ConnectionTechDetail::mono(ConnectionDetailKind::Protocol, "SSH"),
                ConnectionTechDetail::mono(ConnectionDetailKind::Endpoint, "ops@prod:22"),
            ],
        };
        let ev = info.clone().into_plugin_event("ssh", sid);
        assert_eq!(ev.kind, SESSION_EVENT_CONNECTION_INFO);
        assert_eq!(ev.transport_id, "ssh");
        assert_eq!(ev.session_id, sid);
        assert_eq!(SessionConnectionInfo::from_plugin_event(&ev), Some(info));
    }

    #[test]
    fn compacts_ssh_and_tls_algorithm_names() {
        assert_eq!(
            SessionConnectionInfo::compact_algorithm_name("mlkem768x25519-sha256"),
            "mlkem768x25519"
        );
        assert_eq!(
            SessionConnectionInfo::compact_algorithm_name("curve25519-sha256@libssh.org"),
            "curve25519"
        );
        assert_eq!(
            SessionConnectionInfo::compact_algorithm_name("TLS13_AES_256_GCM_SHA384"),
            "AES-256-GCM"
        );
        assert_eq!(
            SessionConnectionInfo::compact_algorithm_name("TLS13_CHACHA20_POLY1305_SHA256"),
            "CHACHA20-POLY1305"
        );
        assert_eq!(
            SessionConnectionInfo::compact_algorithm_name("TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256"),
            "ECDHE-RSA-AES128-GCM"
        );
        assert_eq!(
            SessionConnectionInfo::compact_algorithm_name("TLSv1_3"),
            "TLS 1.3"
        );
        assert_eq!(
            SessionConnectionInfo::compact_algorithm_name(
                "aes128-ctr / chacha20-poly1305@openssh.com"
            ),
            "aes128-ctr / chacha20-poly1305"
        );
        assert_eq!(
            SessionConnectionInfo::compact_algorithm_name("TLS_DHE_RSA_WITH_AES_128_CBC_SHA"),
            "DHE-RSA-AES-128-CBC-SHA"
        );
    }

    #[test]
    fn classifies_tls_security_and_aead_correctly() {
        assert!(SessionConnectionInfo::is_aead_tls_cipher(
            "TLS13_AES_256_GCM_SHA384"
        ));
        assert!(SessionConnectionInfo::is_aead_tls_cipher(
            "TLS13_CHACHA20_POLY1305_SHA256"
        ));
        assert!(!SessionConnectionInfo::is_aead_tls_cipher(
            "TLS_ECDHE_RSA_WITH_AES_256_CBC_SHA384"
        ));

        assert_eq!(
            SessionConnectionInfo::classify_tls_security(
                Some("TLSv1_3"),
                Some("TLS13_AES_256_GCM_SHA384"),
            ),
            (ConnectionSecurityLevel::Modern, vec![])
        );
        assert_eq!(
            SessionConnectionInfo::classify_tls_security(
                Some("TLSv1_0"),
                Some("TLS_RSA_WITH_AES_128_CBC_SHA"),
            ),
            (
                ConnectionSecurityLevel::Legacy,
                vec![
                    ConnectionSecurityWarning::LegacyProtocol,
                    ConnectionSecurityWarning::WeakCipher,
                ]
            )
        );
        assert_eq!(
            SessionConnectionInfo::classify_tls_security(
                Some("TLSv1_2"),
                Some("TLS_RSA_WITH_NULL_SHA256"),
            ),
            (
                ConnectionSecurityLevel::Insecure,
                vec![ConnectionSecurityWarning::PlaintextTransport]
            )
        );
    }

    #[test]
    fn clipboard_summary_includes_security_and_details() {
        let info = SessionConnectionInfo {
            protocol: "RDP".to_string(),
            endpoint: "win.local:3389".to_string(),
            security_level: ConnectionSecurityLevel::Modern,
            key_exchange: Some("NLA/CredSSP · TLS 1.3".to_string()),
            cipher: Some("TLS13_AES_256_GCM_SHA384".to_string()),
            mac: None,
            is_aead: true,
            host_key: Some("X.509".to_string()),
            warnings: Vec::new(),
            details: vec![
                ConnectionTechDetail::mono(ConnectionDetailKind::TlsVersion, "TLS 1.3"),
                ConnectionTechDetail::mono(ConnectionDetailKind::Codec, "RFX/H.264"),
            ],
        };
        let summary = info.format_clipboard_summary();
        assert!(summary.contains("Protocol: RDP"));
        assert!(summary.contains("Endpoint: win.local:3389"));
        assert!(summary.contains("Security: Modern"));
        assert!(summary.contains("TLS Version: TLS 1.3"));
        assert!(summary.contains("Codec: RFX/H.264"));
    }
}
