//! Pure-Rust Remote Desktop Gateway (MS-TSGU over HTTPS) transport & OS Keychain vault for Pawsh.
//!
//! - [`RdpGatewayConfig`] is strictly non-secret (passwords NEVER serialize to `config.toml`).
//! - Gateway passwords live exclusively in the OS Credential Store via [`RdgCredentialVault`]
//!   (backed by `pawsh_ssh::credentials::SystemCredentialStore` under an `"rdg:"` namespace).
//! - TLS uses 100% pure-Rust `rustls` (`ring`) + `tokio-rustls` + `rustls-native-certs`.

use crate::config::RdpTlsCertPolicy;
use crate::rdp::tls::sha256_fingerprint_hex;
use base64::Engine as _;
use pawsh_core::SecretString;
use pawsh_ssh::credentials::{
    CredentialError, CredentialKey, CredentialReadOptions, CredentialStore,
    SecretString as SshSecretString, SystemCredentialStore,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as RustlsError, RootCertStore, SignatureScheme,
};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream as TokioTlsStream;
use uuid::Uuid;
use zeroize::Zeroizing;

pub const DEFAULT_RDG_PORT: u16 = 443;
pub const RDG_HTTP_PATH: &str = "/remoteDesktopGateway/";
pub const MAX_TSGU_PACKET_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TSGU_DATA_PAYLOAD: usize = 32 * 1024;
const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;

pub const PKT_TYPE_HANDSHAKE_REQUEST: u16 = 0x0001;
pub const PKT_TYPE_HANDSHAKE_RESPONSE: u16 = 0x0002;
pub const PKT_TYPE_TUNNEL_CREATE: u16 = 0x0004;
pub const PKT_TYPE_TUNNEL_RESPONSE: u16 = 0x0005;
pub const PKT_TYPE_TUNNEL_AUTHORIZE: u16 = 0x0006;
pub const PKT_TYPE_TUNNEL_AUTH_RESPONSE: u16 = 0x0007;
pub const PKT_TYPE_CHANNEL_CREATE: u16 = 0x0008;
pub const PKT_TYPE_CHANNEL_RESPONSE: u16 = 0x0009;
pub const PKT_TYPE_DATA: u16 = 0x000A;
pub const PKT_TYPE_KEEPALIVE: u16 = 0x000F;
pub const PKT_TYPE_CLOSE_CHANNEL: u16 = 0x0010;
pub const PKT_TYPE_CLOSE_CHANNEL_RESPONSE: u16 = 0x0011;

pub const HTTP_EXTENDED_AUTH_NONE: u16 = 0x0000;
pub const HTTP_TUNNEL_RESPONSE_FIELD_TUNNEL_ID: u16 = 0x0001;
pub const HTTP_TUNNEL_RESPONSE_FIELD_CAPS: u16 = 0x0002;
pub const HTTP_TUNNEL_AUTH_RESPONSE_FIELD_REDIR_FLAGS: u16 = 0x0001;
pub const HTTP_TUNNEL_AUTH_RESPONSE_FIELD_IDLE_TIMEOUT: u16 = 0x0002;
pub const HTTP_CHANNEL_RESPONSE_FIELD_CHANNELID: u16 = 0x0001;
pub const HTTP_CAPABILITY_IDLE_TIMEOUT: u32 = 0x0002;
pub const HTTP_CAPABILITY_MESSAGING_CONSENT_SIGN: u32 = 0x0004;
pub const HTTP_CAPABILITY_MESSAGING_SERVICE_MSG: u32 = 0x0008;
pub const HTTP_CAPABILITY_REAUTH: u32 = 0x0010;
pub const TSGU_PROTOCOL_RDP: u16 = 3;

/// Non-secret RD Gateway configuration persisted on [`crate::config::RdpProfile`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct RdpGatewayConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    pub use_same_credentials: bool,
    pub bypass_for_local: bool,
}

impl Default for RdpGatewayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: DEFAULT_RDG_PORT,
            username: None,
            domain: None,
            use_same_credentials: true,
            bypass_for_local: true,
        }
    }
}

impl RdpGatewayConfig {
    pub fn normalize(&mut self) {
        self.host = self.host.trim().to_string();
        if self.port == 0 {
            self.port = DEFAULT_RDG_PORT;
        }
        self.username = self
            .username
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        self.domain = self
            .domain
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
    }

    pub fn validate(&self) -> Result<(), RdgError> {
        if !self.enabled {
            return Ok(());
        }
        let host = self.host.trim();
        if host.is_empty() {
            return Err(RdgError::InvalidConfig(
                "gateway host is required".to_string(),
            ));
        }
        if host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(RdgError::InvalidConfig(format!(
                "invalid gateway host '{host}'"
            )));
        }
        if self.port == 0 {
            return Err(RdgError::InvalidConfig(
                "gateway port must be 1..=65535".to_string(),
            ));
        }
        Ok(())
    }

    pub fn endpoint_string(&self) -> String {
        let host = self.host.trim();
        if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{}", self.port)
        } else {
            format!("{host}:{}", self.port)
        }
    }

    pub fn should_bypass(&self, target_host: &str) -> bool {
        !self.enabled || (self.bypass_for_local && is_local_address(target_host))
    }

    pub fn is_active_for(&self, target_host: &str) -> bool {
        self.enabled && !self.host.trim().is_empty() && !self.should_bypass(target_host)
    }
}

fn is_local_address(host: &str) -> bool {
    let t = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    if t.is_empty() {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    if lower == "localhost"
        || lower.strip_suffix(".local").is_some()
        || lower.strip_suffix(".lan").is_some()
    {
        return true;
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
            }
            IpAddr::V6(v6) => {
                let s0 = v6.segments()[0];
                v6.is_loopback()
                    || v6.is_unspecified()
                    || (s0 & 0xfe00) == 0xfc00
                    || (s0 & 0xffc0) == 0xfe80
            }
        };
    }
    !lower.contains('.')
}

// --- OS Keychain Integration (`pawsh-ssh`) ---

pub fn gateway_credential_key(gw_host: &str, gw_port: u16, gw_user: &str) -> CredentialKey {
    let host = gw_host.trim().to_ascii_lowercase();
    let port = if gw_port == 0 {
        DEFAULT_RDG_PORT
    } else {
        gw_port
    };
    CredentialKey::proxy_password(&format!("rdg:{host}"), port, gw_user.trim())
}

/// Normalized `(host, port, username)` lookup key for ephemeral staged RD Gateway launch secrets.
pub fn gateway_launch_secret_key(
    gw_host: &str,
    gw_port: u16,
    gw_user: &str,
) -> (String, u16, String) {
    let host = gw_host.trim().to_ascii_lowercase();
    let port = if gw_port == 0 {
        DEFAULT_RDG_PORT
    } else {
        gw_port
    };
    let user = gw_user.trim().to_ascii_lowercase();
    (host, port, user)
}

#[derive(Clone)]
pub struct RdgCredentialVault {
    store: Arc<dyn CredentialStore>,
}

impl std::fmt::Debug for RdgCredentialVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdgCredentialVault")
            .field("backend", &self.store.backend_name())
            .finish()
    }
}

impl Default for RdgCredentialVault {
    fn default() -> Self {
        Self::system()
    }
}

impl RdgCredentialVault {
    pub fn system() -> Self {
        Self {
            store: SystemCredentialStore::default_store(),
        }
    }
    pub fn with_store(store: Arc<dyn CredentialStore>) -> Self {
        Self { store }
    }
    pub fn backend_name(&self) -> &'static str {
        self.store.backend_name()
    }

    fn key_opt(host: &str, port: u16, user: &str) -> Option<CredentialKey> {
        (!host.trim().is_empty()).then(|| gateway_credential_key(host, port, user))
    }

    pub async fn store_password(
        &self,
        gw_host: &str,
        gw_port: u16,
        gw_user: &str,
        password: &SecretString,
    ) -> Result<(), CredentialError> {
        let Some(key) = Self::key_opt(gw_host, gw_port, gw_user) else {
            return Ok(());
        };
        if password.is_empty() {
            return self.store.delete(&key).await;
        }
        self.store
            .store(&key, &SshSecretString::new(password.expose()))
            .await
    }

    pub async fn get_password(
        &self,
        gw_host: &str,
        gw_port: u16,
        gw_user: &str,
        require_os_verification: bool,
    ) -> Result<Option<SecretString>, CredentialError> {
        let Some(key) = Self::key_opt(gw_host, gw_port, gw_user) else {
            return Ok(None);
        };
        let opts = CredentialReadOptions {
            require_user_verification: require_os_verification,
            verification_reason: Some(format!(
                "Unlock RD Gateway password for {gw_user}@{gw_host}:{gw_port}"
            )),
        };
        Ok(self
            .store
            .get(&key, &opts)
            .await?
            .map(|s| SecretString::new(s.expose().to_string())))
    }

    pub async fn has_password(
        &self,
        gw_host: &str,
        gw_port: u16,
        gw_user: &str,
    ) -> Result<bool, CredentialError> {
        match Self::key_opt(gw_host, gw_port, gw_user) {
            Some(key) => self.store.has(&key).await,
            None => Ok(false),
        }
    }

    pub async fn delete_password(
        &self,
        gw_host: &str,
        gw_port: u16,
        gw_user: &str,
    ) -> Result<(), CredentialError> {
        match Self::key_opt(gw_host, gw_port, gw_user) {
            Some(key) => self.store.delete(&key).await,
            None => Ok(()),
        }
    }
}

// --- Errors, Connection Params & HTTP/1.1 Framing ---

#[derive(Debug, Error)]
pub enum RdgError {
    #[error("invalid RD Gateway configuration: {0}")]
    InvalidConfig(String),
    #[error("RD Gateway TLS error: {0}")]
    Tls(String),
    #[error("RD Gateway HTTP error (status {status}): {detail}")]
    Http { status: u16, detail: String },
    #[error("RD Gateway authentication rejected (HTTP {status})")]
    Unauthorized { status: u16 },
    #[error("RD Gateway MS-TSGU protocol error: {0}")]
    Protocol(String),
    #[error("RD Gateway rejected operation with HRESULT 0x{code:08x} ({stage})")]
    ServerRejected { stage: &'static str, code: u32 },
    #[error("RD Gateway I/O error: {0}")]
    Io(#[from] io::Error),
}

#[derive(Clone)]
pub struct RdgConnectParams {
    pub gateway_host: String,
    pub gateway_port: u16,
    pub target_host: String,
    pub target_port: u16,
    pub client_name: String,
    pub username: String,
    pub domain: Option<String>,
    pub password: SecretString,
    pub connect_timeout: Duration,
}

impl std::fmt::Debug for RdgConnectParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdgConnectParams")
            .field("gateway_host", &self.gateway_host)
            .field("gateway_port", &self.gateway_port)
            .field("target_host", &self.target_host)
            .field("target_port", &self.target_port)
            .field("client_name", &self.client_name)
            .field("username", &self.username)
            .field("domain", &self.domain)
            .field("password", &"<redacted>")
            .field("connect_timeout", &self.connect_timeout)
            .finish()
    }
}

pub fn build_basic_auth_header(
    domain: Option<&str>,
    username: &str,
    password: &SecretString,
) -> Option<Zeroizing<String>> {
    let user = username.trim();
    if user.is_empty() && password.is_empty() {
        return None;
    }
    let principal = match domain.map(str::trim).filter(|d| !d.is_empty()) {
        Some(dom) => format!("{dom}\\{user}"),
        None => user.to_string(),
    };
    let raw = Zeroizing::new(format!("{principal}:{}", password.expose()));
    let b64 = Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(raw.as_bytes()));
    Some(Zeroizing::new(format!("Basic {}", b64.as_str())))
}

pub fn format_rdg_connection_id(uuid: Uuid) -> String {
    format!("{{{}}}", uuid.hyphenated().to_string().to_ascii_uppercase())
}

fn build_rdg_http_request(
    method: &str,
    gw_host: &str,
    gw_port: u16,
    conn_id: &str,
    auth: Option<&str>,
    len: u64,
) -> Zeroizing<Vec<u8>> {
    let clean = gw_host.trim().trim_start_matches('[').trim_end_matches(']');
    let h = if clean.contains(':') {
        format!("[{clean}]")
    } else {
        clean.to_string()
    };
    let host_hdr = if gw_port == DEFAULT_RDG_PORT {
        h
    } else {
        format!("{h}:{gw_port}")
    };
    // Pre-size upfront so the Zeroizing<String> never reallocates credential bytes to another buffer.
    let cap = 256
        + method.len()
        + host_hdr.len()
        + conn_id.len()
        + auth.map_or(0, |a| a.len().saturating_add(24));
    let mut req = Zeroizing::new(String::with_capacity(cap));
    let _ = write!(
        req,
        "{method} {RDG_HTTP_PATH} HTTP/1.1\r\nHost: {host_hdr}\r\nCache-Control: no-cache\r\n\
         Connection: Keep-Alive\r\nPragma: no-cache\r\nUser-Agent: Pawsh-RDP/1.0\r\n\
         RDG-Connection-Id: {conn_id}\r\n"
    );
    if let Some(a) = auth {
        let _ = write!(req, "Authorization: {a}\r\n");
    }
    let _ = write!(req, "Content-Length: {len}\r\n\r\n");
    Zeroizing::new(std::mem::take(&mut *req).into_bytes())
}

pub fn build_rdg_out_request(
    gw_host: &str,
    gw_port: u16,
    conn_id: &str,
    auth: Option<&str>,
) -> Zeroizing<Vec<u8>> {
    build_rdg_http_request("RDG_OUT_DATA", gw_host, gw_port, conn_id, auth, 0)
}

pub fn build_rdg_in_request(
    gw_host: &str,
    gw_port: u16,
    conn_id: &str,
    auth: Option<&str>,
) -> Zeroizing<Vec<u8>> {
    build_rdg_http_request(
        "RDG_IN_DATA",
        gw_host,
        gw_port,
        conn_id,
        auth,
        1_073_741_824,
    )
}

pub fn parse_http_response_head(head_bytes: &[u8]) -> Result<(u16, String), RdgError> {
    let text = std::str::from_utf8(head_bytes)
        .map_err(|_| RdgError::Protocol("non-UTF-8 HTTP".to_string()))?;
    let line = text
        .lines()
        .next()
        .ok_or_else(|| RdgError::Protocol("empty HTTP".to_string()))?
        .trim_end_matches('\r');
    let mut parts = line.split_whitespace();
    let proto = parts
        .next()
        .ok_or_else(|| RdgError::Protocol("missing HTTP version".to_string()))?;
    if !proto.starts_with("HTTP/1.") {
        return Err(RdgError::Protocol(format!(
            "unexpected HTTP prefix '{proto}'"
        )));
    }
    let code = parts
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| RdgError::Protocol(format!("invalid status '{line}'")))?;
    Ok((code, line.to_string()))
}

async fn read_http_response_head<R: AsyncRead + Unpin>(
    reader: &mut R,
) -> Result<(u16, String, Vec<u8>), RdgError> {
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 256];
    loop {
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let (status, line) = parse_http_response_head(&buf[..end])?;
            return Ok((status, line, buf[end + 4..].to_vec()));
        }
        if buf.len() >= MAX_HTTP_HEADER_BYTES {
            return Err(RdgError::Protocol(
                "HTTP response header exceeds 16 KiB".to_string(),
            ));
        }
        let n = reader.read(&mut chunk).await?;
        if n == 0 {
            return Err(RdgError::Protocol(
                "gateway closed before HTTP response".to_string(),
            ));
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

// --- MS-TSGU Binary Packet Codec ---

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TsguPacket {
    HandshakeRequest {
        ver_major: u8,
        ver_minor: u8,
        client_version: u16,
        extended_auth: u16,
    },
    HandshakeResponse {
        error_code: u32,
        ver_major: u8,
        ver_minor: u8,
        server_version: u16,
        extended_auth: u16,
    },
    TunnelCreate {
        caps_flags: u32,
        fields_present: u16,
    },
    TunnelResponse {
        server_version: u16,
        status_code: u32,
        fields_present: u16,
        tunnel_id: Option<u32>,
        caps_flags: Option<u32>,
    },
    TunnelAuthorize {
        client_name: String,
    },
    TunnelAuthResponse {
        error_code: u32,
        fields_present: u16,
        redir_flags: Option<u32>,
        idle_timeout: Option<u32>,
    },
    ChannelCreate {
        target_host: String,
        target_port: u16,
        protocol: u16,
    },
    ChannelResponse {
        error_code: u32,
        fields_present: u16,
        channel_id: Option<u32>,
    },
    Data(Vec<u8>),
    KeepAlive,
    CloseChannel {
        status_code: u32,
    },
}

impl TsguPacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::new();
        let ty = match self {
            Self::HandshakeRequest {
                ver_major,
                ver_minor,
                client_version,
                extended_auth,
            } => {
                b.extend_from_slice(&[*ver_major, *ver_minor]);
                put_u16s(&mut b, &[*client_version, *extended_auth]);
                PKT_TYPE_HANDSHAKE_REQUEST
            }
            Self::HandshakeResponse {
                error_code,
                ver_major,
                ver_minor,
                server_version,
                extended_auth,
            } => {
                put_u32(&mut b, *error_code);
                b.extend_from_slice(&[*ver_major, *ver_minor]);
                put_u16s(&mut b, &[*server_version, *extended_auth]);
                PKT_TYPE_HANDSHAKE_RESPONSE
            }
            Self::TunnelCreate {
                caps_flags,
                fields_present,
            } => {
                put_u32(&mut b, *caps_flags);
                put_u16s(&mut b, &[*fields_present, 0]);
                PKT_TYPE_TUNNEL_CREATE
            }
            Self::TunnelResponse {
                server_version,
                status_code,
                fields_present,
                tunnel_id,
                caps_flags,
            } => {
                put_u16s(&mut b, &[*server_version]);
                put_u32(&mut b, *status_code);
                put_u16s(&mut b, &[*fields_present, 0]);
                for v in [*tunnel_id, *caps_flags].into_iter().flatten() {
                    put_u32(&mut b, v);
                }
                PKT_TYPE_TUNNEL_RESPONSE
            }
            Self::TunnelAuthorize { client_name } => {
                let u = encode_utf16le_nul(client_name);
                let cb = u16::try_from(u.len()).unwrap_or(u16::MAX);
                put_u16s(&mut b, &[0, cb]);
                b.extend_from_slice(&u[..usize::from(cb)]);
                PKT_TYPE_TUNNEL_AUTHORIZE
            }
            Self::TunnelAuthResponse {
                error_code,
                fields_present,
                redir_flags,
                idle_timeout,
            } => {
                put_u32(&mut b, *error_code);
                put_u16s(&mut b, &[*fields_present, 0]);
                for v in [*redir_flags, *idle_timeout].into_iter().flatten() {
                    put_u32(&mut b, v);
                }
                PKT_TYPE_TUNNEL_AUTH_RESPONSE
            }
            Self::ChannelCreate {
                target_host,
                target_port,
                protocol,
            } => {
                let u = encode_utf16le_nul(target_host);
                let cb = u16::try_from(u.len()).unwrap_or(u16::MAX);
                b.extend_from_slice(&[1, 0]);
                put_u16s(&mut b, &[*target_port, *protocol, cb]);
                b.extend_from_slice(&u[..usize::from(cb)]);
                PKT_TYPE_CHANNEL_CREATE
            }
            Self::ChannelResponse {
                error_code,
                fields_present,
                channel_id,
            } => {
                put_u32(&mut b, *error_code);
                put_u16s(&mut b, &[*fields_present, 0]);
                if let Some(cid) = channel_id {
                    put_u32(&mut b, *cid);
                }
                PKT_TYPE_CHANNEL_RESPONSE
            }
            Self::Data(payload) => {
                let len = u16::try_from(payload.len().min(usize::from(u16::MAX))).unwrap_or(0);
                put_u16s(&mut b, &[len]);
                b.extend_from_slice(&payload[..usize::from(len)]);
                PKT_TYPE_DATA
            }
            Self::KeepAlive => PKT_TYPE_KEEPALIVE,
            Self::CloseChannel { status_code } => {
                put_u32(&mut b, *status_code);
                PKT_TYPE_CLOSE_CHANNEL
            }
        };
        let mut out = Vec::with_capacity(8 + b.len());
        put_u16s(&mut out, &[ty, 0]);
        put_u32(&mut out, u32::try_from(8 + b.len()).unwrap_or(u32::MAX));
        out.extend_from_slice(&b);
        out
    }

    pub fn decode(raw: &[u8]) -> Result<Self, RdgError> {
        if raw.len() < 8 {
            return Err(RdgError::Protocol(
                "TSGU packet shorter than 8 bytes".to_string(),
            ));
        }
        let ty = u16_le(raw, 0)?;
        let total = usize::try_from(u32_le(raw, 4)?).unwrap_or(usize::MAX);
        if !(8..=MAX_TSGU_PACKET_BYTES).contains(&total) || total > raw.len() {
            return Err(RdgError::Protocol(format!("invalid TSGU length {total}")));
        }
        let b = &raw[8..total];
        match ty {
            PKT_TYPE_HANDSHAKE_REQUEST if b.len() >= 6 => Ok(Self::HandshakeRequest {
                ver_major: b[0],
                ver_minor: b[1],
                client_version: u16_le(b, 2)?,
                extended_auth: u16_le(b, 4)?,
            }),
            PKT_TYPE_HANDSHAKE_RESPONSE if b.len() >= 10 => Ok(Self::HandshakeResponse {
                error_code: u32_le(b, 0)?,
                ver_major: b[4],
                ver_minor: b[5],
                server_version: u16_le(b, 6)?,
                extended_auth: u16_le(b, 8)?,
            }),
            PKT_TYPE_TUNNEL_CREATE if b.len() >= 8 => Ok(Self::TunnelCreate {
                caps_flags: u32_le(b, 0)?,
                fields_present: u16_le(b, 4)?,
            }),
            PKT_TYPE_TUNNEL_RESPONSE if b.len() >= 10 => {
                let (fp, mut off) = (u16_le(b, 6)?, 10);
                let tunnel_id =
                    opt_u32(b, &mut off, fp & HTTP_TUNNEL_RESPONSE_FIELD_TUNNEL_ID != 0)?;
                let caps_flags = opt_u32(b, &mut off, fp & HTTP_TUNNEL_RESPONSE_FIELD_CAPS != 0)?;
                Ok(Self::TunnelResponse {
                    server_version: u16_le(b, 0)?,
                    status_code: u32_le(b, 2)?,
                    fields_present: fp,
                    tunnel_id,
                    caps_flags,
                })
            }
            PKT_TYPE_TUNNEL_AUTHORIZE if b.len() >= 4 => {
                let end = 4usize
                    .saturating_add(usize::from(u16_le(b, 2)?))
                    .min(b.len());
                Ok(Self::TunnelAuthorize {
                    client_name: decode_utf16le_trimmed(&b[4..end]),
                })
            }
            PKT_TYPE_TUNNEL_AUTH_RESPONSE if b.len() >= 8 => {
                let (fp, mut off) = (u16_le(b, 4)?, 8);
                let redir_flags = opt_u32(
                    b,
                    &mut off,
                    fp & HTTP_TUNNEL_AUTH_RESPONSE_FIELD_REDIR_FLAGS != 0,
                )?;
                let idle_timeout = opt_u32(
                    b,
                    &mut off,
                    fp & HTTP_TUNNEL_AUTH_RESPONSE_FIELD_IDLE_TIMEOUT != 0,
                )?;
                Ok(Self::TunnelAuthResponse {
                    error_code: u32_le(b, 0)?,
                    fields_present: fp,
                    redir_flags,
                    idle_timeout,
                })
            }
            PKT_TYPE_CHANNEL_CREATE if b.len() >= 8 => {
                let end = 8usize
                    .saturating_add(usize::from(u16_le(b, 6)?))
                    .min(b.len());
                Ok(Self::ChannelCreate {
                    target_host: decode_utf16le_trimmed(&b[8..end]),
                    target_port: u16_le(b, 2)?,
                    protocol: u16_le(b, 4)?,
                })
            }
            PKT_TYPE_CHANNEL_RESPONSE if b.len() >= 8 => {
                let (fp, mut off) = (u16_le(b, 4)?, 8);
                let channel_id =
                    opt_u32(b, &mut off, fp & HTTP_CHANNEL_RESPONSE_FIELD_CHANNELID != 0)?;
                Ok(Self::ChannelResponse {
                    error_code: u32_le(b, 0)?,
                    fields_present: fp,
                    channel_id,
                })
            }
            PKT_TYPE_DATA if b.len() >= 2 => {
                let cb = usize::from(u16_le(b, 0)?);
                if 2 + cb > b.len() {
                    return Err(RdgError::Protocol("DATA length exceeds body".to_string()));
                }
                Ok(Self::Data(b[2..2 + cb].to_vec()))
            }
            PKT_TYPE_KEEPALIVE => Ok(Self::KeepAlive),
            PKT_TYPE_CLOSE_CHANNEL | PKT_TYPE_CLOSE_CHANNEL_RESPONSE => Ok(Self::CloseChannel {
                status_code: if b.len() >= 4 { u32_le(b, 0)? } else { 0 },
            }),
            other => Err(RdgError::Protocol(format!(
                "unsupported/truncated TSGU 0x{other:04x}"
            ))),
        }
    }
}

pub async fn read_tsgu_packet<R: AsyncRead + Unpin>(
    reader: &mut R,
    left: &mut Vec<u8>,
) -> Result<TsguPacket, RdgError> {
    while left.len() < 8 {
        let mut tmp = [0u8; 256];
        let n = reader.read(&mut tmp).await?;
        if n == 0 {
            return Err(RdgError::Protocol("EOF reading TSGU header".to_string()));
        }
        left.extend_from_slice(&tmp[..n]);
    }
    let total = usize::try_from(u32_le(left, 4)?).unwrap_or(usize::MAX);
    if !(8..=MAX_TSGU_PACKET_BYTES).contains(&total) {
        return Err(RdgError::Protocol(format!("invalid TSGU length {total}")));
    }
    while left.len() < total {
        let mut tmp = vec![0u8; (total - left.len()).min(16 * 1024)];
        let n = reader.read(&mut tmp).await?;
        if n == 0 {
            return Err(RdgError::Protocol("EOF reading TSGU body".to_string()));
        }
        left.extend_from_slice(&tmp[..n]);
    }
    let pkt = TsguPacket::decode(&left[..total])?;
    left.drain(..total);
    Ok(pkt)
}

pub async fn write_tsgu_packet<W: AsyncWrite + Unpin>(
    writer: &mut W,
    pkt: &TsguPacket,
) -> Result<(), RdgError> {
    writer.write_all(&pkt.encode()).await?;
    writer.flush().await?;
    Ok(())
}

// --- Async `RdgTunnelStream<S>` Wrapper ---

pub struct RdgTunnelStream<S> {
    out_stream: S,
    in_stream: S,
    local_addr: SocketAddr,
    gateway_endpoint: String,
    tunnel_id: u32,
    channel_id: u32,
    raw_in_buf: Vec<u8>,
    decoded_payload: Vec<u8>,
    decoded_offset: usize,
    pending_write: Vec<u8>,
    pending_write_offset: usize,
    pending_plain_len: usize,
    eof: bool,
}

impl<S> std::fmt::Debug for RdgTunnelStream<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RdgTunnelStream")
            .field("gateway_endpoint", &self.gateway_endpoint)
            .field("tunnel_id", &self.tunnel_id)
            .field("channel_id", &self.channel_id)
            .finish_non_exhaustive()
    }
}

impl<S> RdgTunnelStream<S> {
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }
    pub fn gateway_endpoint(&self) -> &str {
        &self.gateway_endpoint
    }
    pub const fn tunnel_id(&self) -> u32 {
        self.tunnel_id
    }
    pub const fn channel_id(&self) -> u32 {
        self.channel_id
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for RdgTunnelStream<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        loop {
            if this.decoded_offset < this.decoded_payload.len() {
                let avail = &this.decoded_payload[this.decoded_offset..];
                let n = avail.len().min(buf.remaining());
                buf.put_slice(&avail[..n]);
                this.decoded_offset += n;
                if this.decoded_offset == this.decoded_payload.len() {
                    this.decoded_payload.clear();
                    this.decoded_offset = 0;
                }
                return Poll::Ready(Ok(()));
            }
            if this.raw_in_buf.len() >= 8 {
                let len = match u32_le(&this.raw_in_buf, 4) {
                    Ok(v) => usize::try_from(v).unwrap_or(usize::MAX),
                    Err(e) => {
                        return Poll::Ready(Err(io::Error::new(io::ErrorKind::InvalidData, e)));
                    }
                };
                if !(8..=MAX_TSGU_PACKET_BYTES).contains(&len) {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid TSGU length",
                    )));
                }
                if this.raw_in_buf.len() >= len {
                    let pkt = match TsguPacket::decode(&this.raw_in_buf[..len]) {
                        Ok(p) => p,
                        Err(e) => {
                            return Poll::Ready(Err(io::Error::new(io::ErrorKind::InvalidData, e)));
                        }
                    };
                    this.raw_in_buf.drain(..len);
                    match pkt {
                        TsguPacket::Data(data) if !data.is_empty() => {
                            this.decoded_payload = data;
                            this.decoded_offset = 0;
                            continue;
                        }
                        TsguPacket::CloseChannel { .. } => {
                            this.eof = true;
                            return Poll::Ready(Ok(()));
                        }
                        _ => continue,
                    }
                }
            }
            if this.eof {
                return Poll::Ready(Ok(()));
            }
            let mut tmp = [0u8; 8192];
            let mut tmp_buf = ReadBuf::new(&mut tmp);
            match Pin::new(&mut this.out_stream).poll_read(cx, &mut tmp_buf) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Ready(Ok(())) => {
                    if tmp_buf.filled().is_empty() {
                        this.eof = true;
                        return Poll::Ready(Ok(()));
                    }
                    this.raw_in_buf.extend_from_slice(tmp_buf.filled());
                }
            }
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for RdgTunnelStream<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if buf.is_empty() {
            return Poll::Ready(Ok(0));
        }
        if this.pending_write.is_empty() {
            let take = buf.len().min(MAX_TSGU_DATA_PAYLOAD);
            this.pending_write = TsguPacket::Data(buf[..take].to_vec()).encode();
            this.pending_write_offset = 0;
            this.pending_plain_len = take;
        }
        if drain_pending_write(this, cx)?.is_pending() {
            return Poll::Pending;
        }
        let written = this.pending_plain_len;
        this.pending_plain_len = 0;
        Poll::Ready(Ok(written))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if drain_pending_write(this, cx)?.is_pending() {
            return Poll::Pending;
        }
        this.pending_plain_len = 0;
        Pin::new(&mut this.in_stream).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().in_stream).poll_shutdown(cx)
    }
}

fn drain_pending_write<S: AsyncWrite + Unpin>(
    this: &mut RdgTunnelStream<S>,
    cx: &mut Context<'_>,
) -> Poll<io::Result<()>> {
    while this.pending_write_offset < this.pending_write.len() {
        let slice = &this.pending_write[this.pending_write_offset..];
        match Pin::new(&mut this.in_stream).poll_write(cx, slice) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(err)) => {
                this.pending_write.clear();
                this.pending_write_offset = 0;
                this.pending_plain_len = 0;
                return Poll::Ready(Err(err));
            }
            Poll::Ready(Ok(0)) => {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "RDG upstream closed",
                )));
            }
            Poll::Ready(Ok(n)) => this.pending_write_offset += n,
        }
    }
    this.pending_write.clear();
    this.pending_write_offset = 0;
    Poll::Ready(Ok(()))
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    out_s: &mut S,
    in_s: &mut S,
    left: &mut Vec<u8>,
    req: &TsguPacket,
) -> Result<TsguPacket, RdgError> {
    write_tsgu_packet(in_s, req).await?;
    read_tsgu_packet(out_s, left).await
}

fn check_status(stage: &'static str, code: u32) -> Result<(), RdgError> {
    if code == 0 {
        Ok(())
    } else {
        Err(RdgError::ServerRejected { stage, code })
    }
}

pub async fn connect_rdg_over_streams<S: AsyncRead + AsyncWrite + Unpin>(
    mut out_s: S,
    mut in_s: S,
    local_addr: SocketAddr,
    params: &RdgConnectParams,
) -> Result<RdgTunnelStream<S>, RdgError> {
    let cid = format_rdg_connection_id(Uuid::new_v4());
    let auth =
        build_basic_auth_header(params.domain.as_deref(), &params.username, &params.password);
    let out_req = build_rdg_out_request(
        &params.gateway_host,
        params.gateway_port,
        &cid,
        auth.as_deref().map(String::as_str),
    );
    out_s.write_all(&out_req).await?;
    drop(out_req);
    out_s.flush().await?;
    let (status, detail, mut left) = read_http_response_head(&mut out_s).await?;
    if matches!(status, 401 | 403) {
        return Err(RdgError::Unauthorized { status });
    }
    if status != 200 {
        return Err(RdgError::Http { status, detail });
    }
    let in_req = build_rdg_in_request(
        &params.gateway_host,
        params.gateway_port,
        &cid,
        auth.as_deref().map(String::as_str),
    );
    // Drop Base64 Basic-Auth header immediately after serializing the HTTP request buffers.
    drop(auth);
    in_s.write_all(&in_req).await?;
    drop(in_req);
    in_s.flush().await?;

    let hs = TsguPacket::HandshakeRequest {
        ver_major: 1,
        ver_minor: 0,
        client_version: 0,
        extended_auth: HTTP_EXTENDED_AUTH_NONE,
    };
    let TsguPacket::HandshakeResponse { error_code, .. } =
        exchange(&mut out_s, &mut in_s, &mut left, &hs).await?
    else {
        return Err(RdgError::Protocol(
            "expected HANDSHAKE_RESPONSE".to_string(),
        ));
    };
    check_status("handshake", error_code)?;

    // Advertise 0 optional capabilities so the gateway does not emit unsupported optional
    // notifications (CONSENT_SIGN / SERVICE_MSG / REAUTH) that would abort the tunnel.
    let tc = TsguPacket::TunnelCreate {
        caps_flags: 0,
        fields_present: 0,
    };
    let TsguPacket::TunnelResponse {
        status_code,
        tunnel_id,
        ..
    } = exchange(&mut out_s, &mut in_s, &mut left, &tc).await?
    else {
        return Err(RdgError::Protocol("expected TUNNEL_RESPONSE".to_string()));
    };
    check_status("tunnel_create", status_code)?;

    let ta = TsguPacket::TunnelAuthorize {
        client_name: params.client_name.clone(),
    };
    let TsguPacket::TunnelAuthResponse { error_code, .. } =
        exchange(&mut out_s, &mut in_s, &mut left, &ta).await?
    else {
        return Err(RdgError::Protocol(
            "expected TUNNEL_AUTH_RESPONSE".to_string(),
        ));
    };
    check_status("tunnel_authorize", error_code)?;

    let cc = TsguPacket::ChannelCreate {
        target_host: params.target_host.clone(),
        target_port: params.target_port,
        protocol: TSGU_PROTOCOL_RDP,
    };
    let TsguPacket::ChannelResponse {
        error_code,
        channel_id,
        ..
    } = exchange(&mut out_s, &mut in_s, &mut left, &cc).await?
    else {
        return Err(RdgError::Protocol("expected CHANNEL_RESPONSE".to_string()));
    };
    check_status("channel_create", error_code)?;

    Ok(RdgTunnelStream {
        out_stream: out_s,
        in_stream: in_s,
        local_addr,
        gateway_endpoint: format!("{}:{}", params.gateway_host, params.gateway_port),
        tunnel_id: tunnel_id.unwrap_or(0),
        channel_id: channel_id.unwrap_or(0),
        raw_in_buf: left,
        decoded_payload: Vec::new(),
        decoded_offset: 0,
        pending_write: Vec::new(),
        pending_write_offset: 0,
        pending_plain_len: 0,
        eof: false,
    })
}

// --- Pure-Rust `rustls` + `tokio-rustls` HTTPS Dialer ---

pub fn build_rdg_tls_config(
    policy: RdpTlsCertPolicy,
    pinned_fingerprint_hex: Option<String>,
) -> Result<ClientConfig, RdgError> {
    #[allow(
        deprecated,
        reason = "rustls ring default_provider matches Pawsh's pure-Rust workspace policy without aws-lc-sys/CMake"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| RdgError::Tls(e.to_string()))?;
    let mut roots = RootCertStore::empty();
    for cert in rustls_native_certs::load_native_certs().certs {
        let _ = roots.add(cert);
    }
    if policy == RdpTlsCertPolicy::Strict {
        if roots.is_empty() {
            return Err(RdgError::Tls(
                "no OS root certificates available".to_string(),
            ));
        }
        return Ok(builder.with_root_certificates(roots).with_no_client_auth());
    }
    let accept_any = policy == RdpTlsCertPolicy::AcceptInvalid;
    let webpki = (!accept_any && !roots.is_empty())
        .then(|| {
            rustls::client::WebPkiServerVerifier::builder_with_provider(
                Arc::new(roots),
                Arc::clone(&provider),
            )
            .build()
            .ok()
        })
        .flatten();
    let verifier = Arc::new(RdgCertVerifier {
        provider,
        webpki,
        pinned_fingerprint_hex,
        accept_any,
    });
    Ok(builder
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth())
}

pub async fn connect_rdg_tls_tunnel(
    params: &RdgConnectParams,
    cert_policy: RdpTlsCertPolicy,
    pinned_fingerprint_hex: Option<String>,
) -> Result<RdgTunnelStream<TokioTlsStream<TcpStream>>, RdgError> {
    let gw_host = params.gateway_host.trim();
    if gw_host.is_empty() || params.gateway_port == 0 {
        return Err(RdgError::InvalidConfig(
            "RD Gateway host and port are required".to_string(),
        ));
    }
    let tls_cfg = tokio::task::spawn_blocking(move || {
        build_rdg_tls_config(cert_policy, pinned_fingerprint_hex)
    })
    .await
    .map_err(|e| RdgError::Tls(format!("TLS config task failed: {e}")))??;
    let connector = TlsConnector::from(Arc::new(tls_cfg));
    let trimmed = gw_host.trim_start_matches('[').trim_end_matches(']');
    let sni = ServerName::try_from(trimmed.to_string())
        .map_err(|_| RdgError::Tls(format!("invalid TLS SNI '{trimmed}'")))?;
    let dial = if trimmed.contains(':') {
        format!("[{trimmed}]:{}", params.gateway_port)
    } else {
        format!("{trimmed}:{}", params.gateway_port)
    };
    let (out_tls, local) =
        dial_tls_leg(&dial, sni.clone(), &connector, params.connect_timeout).await?;
    let (in_tls, _) = dial_tls_leg(&dial, sni, &connector, params.connect_timeout).await?;
    tokio::time::timeout(
        params.connect_timeout,
        connect_rdg_over_streams(out_tls, in_tls, local, params),
    )
    .await
    .map_err(|_| {
        RdgError::Io(io::Error::new(
            io::ErrorKind::TimedOut,
            "RD Gateway handshake timed out",
        ))
    })?
}

async fn dial_tls_leg(
    dial: &str,
    sni: ServerName<'static>,
    conn: &TlsConnector,
    timeout: Duration,
) -> Result<(TokioTlsStream<TcpStream>, SocketAddr), RdgError> {
    let tcp = tokio::time::timeout(timeout, TcpStream::connect(dial))
        .await
        .map_err(|_| {
            RdgError::Io(io::Error::new(io::ErrorKind::TimedOut, "RDG TCP timed out"))
        })??;
    let _ = tcp.set_nodelay(true);
    let local = tcp
        .local_addr()
        .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 0)));
    let tls = tokio::time::timeout(timeout, conn.connect(sni, tcp))
        .await
        .map_err(|_| {
            RdgError::Io(io::Error::new(
                io::ErrorKind::TimedOut,
                "RDG TLS handshake timed out",
            ))
        })?
        .map_err(|e| RdgError::Tls(e.to_string()))?;
    Ok((tls, local))
}

#[derive(Debug)]
struct RdgCertVerifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
    webpki: Option<Arc<rustls::client::WebPkiServerVerifier>>,
    pinned_fingerprint_hex: Option<String>,
    accept_any: bool,
}

impl ServerCertVerifier for RdgCertVerifier {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        inter: &[CertificateDer<'_>],
        sni: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        if self.accept_any {
            return Ok(ServerCertVerified::assertion());
        }
        if let Some(ref v) = self.webpki
            && v.verify_server_cert(leaf, inter, sni, ocsp, now).is_ok()
        {
            return Ok(ServerCertVerified::assertion());
        }
        let fp = sha256_fingerprint_hex(leaf.as_ref());
        if self
            .pinned_fingerprint_hex
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case(&fp))
        {
            return Ok(ServerCertVerified::assertion());
        }
        Err(RustlsError::General(format!(
            "RDG certificate untrusted (SHA-256: {fp})"
        )))
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls12_signature(
            m,
            c,
            d,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls13_signature(
            m,
            c,
            d,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn put_u16s(out: &mut Vec<u8>, vals: &[u16]) {
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}
fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn u16_le(d: &[u8], o: usize) -> Result<u16, RdgError> {
    d.get(o..o + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| RdgError::Protocol("EOF u16".to_string()))
}
fn u32_le(d: &[u8], o: usize) -> Result<u32, RdgError> {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| RdgError::Protocol("EOF u32".to_string()))
}
fn opt_u32(d: &[u8], o: &mut usize, present: bool) -> Result<Option<u32>, RdgError> {
    if present && *o + 4 <= d.len() {
        let v = u32_le(d, *o)?;
        *o += 4;
        Ok(Some(v))
    } else {
        Ok(None)
    }
}
fn encode_utf16le_nul(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((s.len() + 1) * 2);
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}
fn decode_utf16le_trimmed(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&p| u16::from_le_bytes(p))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
#[path = "gateway_tests.rs"]
mod tests;
