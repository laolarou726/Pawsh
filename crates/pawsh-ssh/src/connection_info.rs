//! Negotiated SSH transport cryptographic metadata and security-level classification.
//!
//! Captured inside `russh::client::Handler::kex_done` (for both the initial handshake and every
//! subsequent rekey) without touching or storing the raw KEX shared secret.

use pawsh_core::{
    ConnectionDetailKind, ConnectionSecurityLevel, ConnectionSecurityWarning, ConnectionTechDetail,
    SessionConnectionInfo,
};
use russh::Names;
use russh::compression::Compression;
use serde::{Deserialize, Serialize};

/// Overall security rating derived from the negotiated SSH algorithms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SshSecurityLevel {
    /// Hybrid post-quantum key exchange (`mlkem*` / `sntrup761x25519*`) with strong modern crypto.
    PostQuantum,
    /// Modern strong algorithms across KEX, cipher, MAC/AEAD, and host key.
    Modern,
    /// One or more legacy/deprecated algorithms negotiated (SHA-1, CBC, 3DES, RC4, DSA).
    Legacy,
    /// Plaintext cipher (`none`/`clear`), missing KEX (`none`), or non-AEAD `none` MAC.
    Insecure,
}

impl SshSecurityLevel {
    /// Canonical English label used in plain-text clipboard summaries.
    pub const fn as_label(self) -> &'static str {
        match self {
            Self::PostQuantum => "Post-Quantum",
            Self::Modern => "Modern",
            Self::Legacy => "Legacy",
            Self::Insecure => "Insecure",
        }
    }
}

/// Specific cryptographic weakness detected in a negotiated SSH session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SshWeakCryptoReason {
    WeakKex,
    WeakCipher,
    WeakMac,
    WeakHostKey,
    PlaintextCipher,
    NoKex,
    NoMac,
}

/// Snapshot of the algorithms negotiated for a live SSH connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshConnectionInfo {
    pub kex_algorithm: String,
    pub host_key_algorithm: String,
    pub cipher_c2s: String,
    pub cipher_s2c: String,
    /// Client-to-server MAC algorithm (`None` when `cipher_c2s` is AEAD with integrated auth).
    pub mac_c2s: Option<String>,
    /// Server-to-client MAC algorithm (`None` when `cipher_s2c` is AEAD with integrated auth).
    pub mac_s2c: Option<String>,
    pub compression_c2s: String,
    pub compression_s2c: String,
    pub strict_kex: bool,
    pub server_version: Option<String>,
    pub rekey_count: u32,
}

impl SshConnectionInfo {
    /// Builds an [`SshConnectionInfo`] from `russh::client::Handler::kex_done` inputs.
    ///
    /// Note: `russh::negotiation::Names` still populates `client_mac`/`server_mac` even for AEAD
    /// ciphers whenever KEXINIT intersects on a MAC, so we explicitly clear MACs when the
    /// corresponding directional cipher provides integrated AEAD authentication.
    pub fn from_russh_kex(names: &Names, remote_sshid: &[u8], rekey_count: u32) -> Self {
        let cipher_c2s = names.client_cipher.as_ref().to_string();
        let cipher_s2c = names.server_cipher.as_ref().to_string();

        let mac_c2s = if Self::is_aead_cipher(&cipher_c2s) {
            None
        } else {
            Some(names.client_mac.as_ref().to_string())
        };
        let mac_s2c = if Self::is_aead_cipher(&cipher_s2c) {
            None
        } else {
            Some(names.server_mac.as_ref().to_string())
        };

        let server_version = sanitize_remote_sshid(remote_sshid);

        Self {
            kex_algorithm: names.kex.as_ref().to_string(),
            host_key_algorithm: names.key.as_str().to_string(),
            cipher_c2s,
            cipher_s2c,
            mac_c2s,
            mac_s2c,
            compression_c2s: compression_name(&names.client_compression).to_string(),
            compression_s2c: compression_name(&names.server_compression).to_string(),
            strict_kex: names.strict_kex(),
            server_version,
            rekey_count,
        }
    }

    /// Returns `true` for AEAD SSH ciphers that authenticate packets without a separate MAC.
    pub fn is_aead_cipher(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        lower.starts_with("chacha20-poly1305")
            || lower.ends_with("-gcm@openssh.com")
            || (lower.starts_with("aes") && lower.contains("-gcm"))
    }

    /// Returns `true` for hybrid post-quantum key exchange algorithms.
    pub fn is_post_quantum_kex(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        lower.starts_with("mlkem") || lower.starts_with("sntrup761x25519")
    }

    /// Returns a deduplicated list of weak or insecure cryptographic reasons detected.
    pub fn weak_reasons(&self) -> Vec<SshWeakCryptoReason> {
        let mut reasons = Vec::new();
        let mut push_unique = |reason: SshWeakCryptoReason| {
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
        };

        let kex_lower = self.kex_algorithm.to_ascii_lowercase();
        if kex_lower == "none" {
            push_unique(SshWeakCryptoReason::NoKex);
        } else if kex_lower.contains("sha1") || kex_lower.contains("group1-") {
            push_unique(SshWeakCryptoReason::WeakKex);
        }

        for cipher in [&self.cipher_c2s, &self.cipher_s2c] {
            let lower = cipher.to_ascii_lowercase();
            if lower == "none" || lower == "clear" {
                push_unique(SshWeakCryptoReason::PlaintextCipher);
            } else if lower.ends_with("-cbc")
                || lower.contains("3des")
                || lower.starts_with("arcfour")
                || lower.starts_with("rc4")
            {
                push_unique(SshWeakCryptoReason::WeakCipher);
            }
        }

        for mac in [self.mac_c2s.as_deref(), self.mac_s2c.as_deref()]
            .into_iter()
            .flatten()
        {
            let lower = mac.to_ascii_lowercase();
            if lower == "none" {
                push_unique(SshWeakCryptoReason::NoMac);
            } else if lower.contains("sha1") || lower.contains("md5") {
                push_unique(SshWeakCryptoReason::WeakMac);
            }
        }

        let hk_lower = self.host_key_algorithm.to_ascii_lowercase();
        if matches!(
            hk_lower.as_str(),
            "ssh-rsa" | "ssh-rsa-cert-v01@openssh.com" | "ssh-dss" | "ssh-dss-cert-v01@openssh.com"
        ) {
            push_unique(SshWeakCryptoReason::WeakHostKey);
        }

        reasons
    }

    /// Classifies the overall security level of this connection.
    pub fn security_level(&self) -> SshSecurityLevel {
        let reasons = self.weak_reasons();
        if reasons.iter().any(|r| {
            matches!(
                r,
                SshWeakCryptoReason::PlaintextCipher
                    | SshWeakCryptoReason::NoKex
                    | SshWeakCryptoReason::NoMac
            )
        }) {
            return SshSecurityLevel::Insecure;
        }
        if !reasons.is_empty() {
            return SshSecurityLevel::Legacy;
        }
        if Self::is_post_quantum_kex(&self.kex_algorithm) {
            return SshSecurityLevel::PostQuantum;
        }
        SshSecurityLevel::Modern
    }

    /// Returns the cipher string, collapsing identical client-to-server and server-to-client values.
    pub fn display_cipher(&self) -> String {
        if self.cipher_c2s == self.cipher_s2c {
            self.cipher_c2s.clone()
        } else {
            format!("{} / {}", self.cipher_c2s, self.cipher_s2c)
        }
    }

    /// Returns the MAC string (`None` when both directions use AEAD integrated authentication).
    pub fn display_mac(&self) -> Option<String> {
        match (&self.mac_c2s, &self.mac_s2c) {
            (None, None) => None,
            (Some(c), Some(s)) if c == s => Some(c.clone()),
            (c, s) => Some(format!(
                "{} / {}",
                c.as_deref().unwrap_or("AEAD"),
                s.as_deref().unwrap_or("AEAD")
            )),
        }
    }

    /// Returns the compression string, collapsing identical directions.
    pub fn display_compression(&self) -> String {
        if self.compression_c2s == self.compression_s2c {
            self.compression_c2s.clone()
        } else {
            format!("{} / {}", self.compression_c2s, self.compression_s2c)
        }
    }

    /// Shortens verbose standard SSH algorithm identifiers for compact status-bar display.
    pub fn compact_algorithm_name(name: &str) -> String {
        let lower = name.to_ascii_lowercase();
        let mapped = match lower.as_str() {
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
        if let Some(short) = mapped {
            return short.to_string();
        }
        if let Some(stripped) = name
            .strip_suffix("@openssh.com")
            .or_else(|| name.strip_suffix("@libssh.org"))
        {
            return stripped.to_string();
        }
        name.to_string()
    }

    /// Converts this SSH-specific snapshot into the unified transport-agnostic
    /// [`SessionConnectionInfo`] consumed by `pawsh.status_bar`.
    pub fn to_session_connection_info(
        &self,
        endpoint: &str,
        jump_host: Option<&str>,
    ) -> SessionConnectionInfo {
        let security_level = match self.security_level() {
            SshSecurityLevel::PostQuantum => ConnectionSecurityLevel::PostQuantum,
            SshSecurityLevel::Modern => ConnectionSecurityLevel::Modern,
            SshSecurityLevel::Legacy => ConnectionSecurityLevel::Legacy,
            SshSecurityLevel::Insecure => ConnectionSecurityLevel::Insecure,
        };
        let warnings = self
            .weak_reasons()
            .into_iter()
            .map(|r| match r {
                SshWeakCryptoReason::WeakKex => ConnectionSecurityWarning::WeakKex,
                SshWeakCryptoReason::WeakCipher => ConnectionSecurityWarning::WeakCipher,
                SshWeakCryptoReason::WeakMac => ConnectionSecurityWarning::WeakMac,
                SshWeakCryptoReason::WeakHostKey => ConnectionSecurityWarning::WeakHostKey,
                SshWeakCryptoReason::PlaintextCipher => {
                    ConnectionSecurityWarning::PlaintextTransport
                }
                SshWeakCryptoReason::NoKex => ConnectionSecurityWarning::NoKeyExchange,
                SshWeakCryptoReason::NoMac => ConnectionSecurityWarning::NoMac,
            })
            .collect();

        let is_aead = self.mac_c2s.is_none() && self.mac_s2c.is_none();
        let display_cipher = self.display_cipher();
        let display_mac = self.display_mac();

        let mut details = Vec::with_capacity(11);
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::Protocol,
            "SSH",
        ));
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::Endpoint,
            endpoint,
        ));
        if let Some(jump) = jump_host.map(str::trim).filter(|s| !s.is_empty()) {
            details.push(ConnectionTechDetail::mono(
                ConnectionDetailKind::Tunnel,
                jump,
            ));
        }
        if let Some(ref sv) = self.server_version {
            details.push(ConnectionTechDetail::mono(
                ConnectionDetailKind::ServerVersion,
                sv.clone(),
            ));
        }
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::KeyExchange,
            self.kex_algorithm.clone(),
        ));
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::Cipher,
            display_cipher.clone(),
        ));
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::Mac,
            display_mac
                .clone()
                .unwrap_or_else(|| "AEAD (integrated)".to_string()),
        ));
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::HostKey,
            self.host_key_algorithm.clone(),
        ));
        details.push(ConnectionTechDetail::mono(
            ConnectionDetailKind::Compression,
            self.display_compression(),
        ));
        details.push(ConnectionTechDetail::text(
            ConnectionDetailKind::StrictKex,
            if self.strict_kex {
                "Enabled"
            } else {
                "Not negotiated"
            },
        ));
        if self.rekey_count > 0 {
            details.push(ConnectionTechDetail::mono(
                ConnectionDetailKind::Rekeys,
                self.rekey_count.to_string(),
            ));
        }

        SessionConnectionInfo {
            protocol: "SSH".to_string(),
            endpoint: endpoint.to_string(),
            security_level,
            key_exchange: Some(self.kex_algorithm.clone()),
            cipher: Some(display_cipher),
            mac: display_mac,
            is_aead,
            host_key: Some(self.host_key_algorithm.clone()),
            warnings,
            details,
        }
    }

    /// Formats a clean multi-line plain-text summary suitable for copying to the clipboard.
    pub fn format_clipboard_summary(&self, endpoint: &str) -> String {
        let mut lines = Vec::with_capacity(10);
        lines.push(format!("Host: {endpoint}"));
        lines.push(format!("Security: {}", self.security_level().as_label()));
        if let Some(ref sv) = self.server_version {
            lines.push(format!("Server: {sv}"));
        }
        lines.push(format!("Key Exchange: {}", self.kex_algorithm));
        lines.push(format!("Encryption: {}", self.display_cipher()));
        let mac_text = self
            .display_mac()
            .unwrap_or_else(|| "AEAD (integrated)".to_string());
        lines.push(format!("Integrity (MAC): {mac_text}"));
        lines.push(format!("Host Key: {}", self.host_key_algorithm));
        lines.push(format!("Compression: {}", self.display_compression()));
        lines.push(format!(
            "Strict KEX: {}",
            if self.strict_kex {
                "Enabled"
            } else {
                "Not negotiated"
            }
        ));
        if self.rekey_count > 0 {
            lines.push(format!("Rekeys: {}", self.rekey_count));
        }
        lines.join("\n")
    }
}

fn compression_name(compression: &Compression) -> &'static str {
    match compression {
        Compression::None => "none",
        Compression::Zlib => "zlib",
        Compression::ZlibOpenSSH => "zlib@openssh.com",
    }
}

fn sanitize_remote_sshid(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_modern() -> SshConnectionInfo {
        SshConnectionInfo {
            kex_algorithm: "curve25519-sha256".to_string(),
            host_key_algorithm: "ssh-ed25519".to_string(),
            cipher_c2s: "chacha20-poly1305@openssh.com".to_string(),
            cipher_s2c: "chacha20-poly1305@openssh.com".to_string(),
            mac_c2s: None,
            mac_s2c: None,
            compression_c2s: "none".to_string(),
            compression_s2c: "none".to_string(),
            strict_kex: true,
            server_version: Some("SSH-2.0-OpenSSH_9.9".to_string()),
            rekey_count: 0,
        }
    }

    #[test]
    fn classifies_post_quantum_modern_legacy_and_insecure_levels() {
        let mut pq = sample_modern();
        pq.kex_algorithm = "mlkem768x25519-sha256".to_string();
        assert_eq!(pq.security_level(), SshSecurityLevel::PostQuantum);
        assert_eq!(pq.weak_reasons(), Vec::new());

        let mut pq_sntrup = sample_modern();
        pq_sntrup.kex_algorithm = "sntrup761x25519-sha512@openssh.com".to_string();
        assert_eq!(pq_sntrup.security_level(), SshSecurityLevel::PostQuantum);

        let modern = sample_modern();
        assert_eq!(modern.security_level(), SshSecurityLevel::Modern);
        assert_eq!(modern.weak_reasons(), Vec::new());

        // Legacy KEX + cipher + MAC + host key
        let legacy = SshConnectionInfo {
            kex_algorithm: "diffie-hellman-group1-sha1".to_string(),
            host_key_algorithm: "ssh-rsa".to_string(),
            cipher_c2s: "aes128-cbc".to_string(),
            cipher_s2c: "aes128-cbc".to_string(),
            mac_c2s: Some("hmac-sha1".to_string()),
            mac_s2c: Some("hmac-sha1".to_string()),
            compression_c2s: "none".to_string(),
            compression_s2c: "none".to_string(),
            strict_kex: false,
            server_version: None,
            rekey_count: 0,
        };
        assert_eq!(legacy.security_level(), SshSecurityLevel::Legacy);
        assert_eq!(
            legacy.weak_reasons(),
            vec![
                SshWeakCryptoReason::WeakKex,
                SshWeakCryptoReason::WeakCipher,
                SshWeakCryptoReason::WeakMac,
                SshWeakCryptoReason::WeakHostKey,
            ]
        );

        // Plaintext cipher overrides legacy and classifies as Insecure
        let mut plaintext = sample_modern();
        plaintext.cipher_s2c = "none".to_string();
        assert_eq!(plaintext.security_level(), SshSecurityLevel::Insecure);
        assert!(
            plaintext
                .weak_reasons()
                .contains(&SshWeakCryptoReason::PlaintextCipher)
        );

        // Non-AEAD none MAC classifies as Insecure
        let mut no_mac = sample_modern();
        no_mac.cipher_c2s = "aes256-ctr".to_string();
        no_mac.mac_c2s = Some("none".to_string());
        assert_eq!(no_mac.security_level(), SshSecurityLevel::Insecure);
        assert!(no_mac.weak_reasons().contains(&SshWeakCryptoReason::NoMac));

        // Missing KEX classifies as Insecure
        let mut no_kex = sample_modern();
        no_kex.kex_algorithm = "none".to_string();
        assert_eq!(no_kex.security_level(), SshSecurityLevel::Insecure);
        assert!(no_kex.weak_reasons().contains(&SshWeakCryptoReason::NoKex));
    }

    #[test]
    fn compact_algorithm_names_and_asymmetric_display_helpers() {
        assert_eq!(
            SshConnectionInfo::compact_algorithm_name("mlkem768x25519-sha256"),
            "mlkem768x25519"
        );
        assert_eq!(
            SshConnectionInfo::compact_algorithm_name("curve25519-sha256@libssh.org"),
            "curve25519"
        );
        assert_eq!(
            SshConnectionInfo::compact_algorithm_name("diffie-hellman-group-exchange-sha256"),
            "dh-gex-sha256"
        );
        assert_eq!(
            SshConnectionInfo::compact_algorithm_name("chacha20-poly1305@openssh.com"),
            "chacha20-poly1305"
        );
        assert_eq!(
            SshConnectionInfo::compact_algorithm_name("aes256-gcm@openssh.com"),
            "aes256-gcm"
        );
        assert_eq!(
            SshConnectionInfo::compact_algorithm_name("hmac-sha2-512-etm@openssh.com"),
            "hmac-sha2-512-etm"
        );
        assert_eq!(
            SshConnectionInfo::compact_algorithm_name("ssh-ed25519-cert-v01@openssh.com"),
            "ed25519-cert"
        );
        assert_eq!(
            SshConnectionInfo::compact_algorithm_name("ecdsa-sha2-nistp384"),
            "ecdsa-p384"
        );
        assert_eq!(
            SshConnectionInfo::compact_algorithm_name("custom-algo"),
            "custom-algo"
        );

        let mut asym = sample_modern();
        asym.cipher_c2s = "aes128-ctr".to_string();
        asym.mac_c2s = Some("hmac-sha2-256-etm@openssh.com".to_string());
        asym.compression_s2c = "zlib@openssh.com".to_string();
        assert_eq!(
            asym.display_cipher(),
            "aes128-ctr / chacha20-poly1305@openssh.com"
        );
        assert_eq!(
            asym.display_mac().as_deref(),
            Some("hmac-sha2-256-etm@openssh.com / AEAD")
        );
        assert_eq!(asym.display_compression(), "none / zlib@openssh.com");
    }

    #[test]
    fn aead_detection_and_clipboard_summary() {
        assert!(SshConnectionInfo::is_aead_cipher(
            "chacha20-poly1305@openssh.com"
        ));
        assert!(SshConnectionInfo::is_aead_cipher("aes256-gcm@openssh.com"));
        assert!(SshConnectionInfo::is_aead_cipher("aes128-gcm@openssh.com"));
        assert!(!SshConnectionInfo::is_aead_cipher("aes256-ctr"));
        assert!(!SshConnectionInfo::is_aead_cipher("aes128-cbc"));

        let mut info = sample_modern();
        info.rekey_count = 2;
        let summary = info.format_clipboard_summary("ops@example.com:22");
        assert!(summary.contains("Host: ops@example.com:22"));
        assert!(summary.contains("Security: Modern"));
        assert!(summary.contains("Server: SSH-2.0-OpenSSH_9.9"));
        assert!(summary.contains("Key Exchange: curve25519-sha256"));
        assert!(summary.contains("Encryption: chacha20-poly1305@openssh.com"));
        assert!(summary.contains("Integrity (MAC): AEAD (integrated)"));
        assert!(summary.contains("Host Key: ssh-ed25519"));
        assert!(summary.contains("Strict KEX: Enabled"));
        assert!(summary.contains("Rekeys: 2"));
    }

    #[test]
    fn sanitize_remote_sshid_strips_control_chars() {
        assert_eq!(
            sanitize_remote_sshid(b"SSH-2.0-OpenSSH_9.9\r\n").as_deref(),
            Some("SSH-2.0-OpenSSH_9.9")
        );
        assert_eq!(sanitize_remote_sshid(b"\r\n  "), None);
        assert_eq!(sanitize_remote_sshid(b""), None);
    }
}
