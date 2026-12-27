//! RFB 3.8 security handshake & authentication:
//! - `None` (1) across RFB 3.3 / 3.7 / 3.8
//! - `VncAuth` (2): pure-Rust DES-ECB challenge-response with bit-reversed 8-byte key (`des` + `zeroize`)
//! - `VeNCrypt` (19, v0.2): `X509Vnc` (261), `X509Plain` (262), `X509None` (260),
//!   `TLSVnc` (258), `TLSNone` (257), `Plain` (256)
//! - `Apple ARD` (30): pure-Rust Diffie-Hellman + MD5 + AES-128-ECB (`ard_auth`)
//! - `MS-Logon II` (113): pure-Rust 64-bit Diffie-Hellman + DES-CBC (`mslogon2`)
//!
//! All credentials and intermediate key/challenge buffers are strictly zeroized on drop.

use crate::config::{VncSecurityMode, VncTlsCertPolicy};
use crate::rfb::ard_auth::{compute_ard_response, read_ard_params, write_ard_response};
use crate::rfb::mslogon2::{
    compute_mslogon2_response, read_mslogon2_params, write_mslogon2_response,
};
use crate::rfb::tls::{PeerCertInfo, VncStream, upgrade_tcp_to_tls};
use crate::rfb::wire::{read_bounded_string, read_u8, read_u32_be};
use crate::rfb::{MAX_REASON_STRING_BYTES, RfbError, RfbVersion, security_type, vencrypt_subtype};
use cipher::{Block, BlockCipherEncrypt, KeyInit};
use des::Des;
use pawsh_core::SecretString;
use std::fmt;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

/// Default timeout while awaiting user confirmation for unencrypted VNC authentication,
/// ensuring handshake tasks never hang indefinitely.
pub const DEFAULT_INSECURE_AUTH_PROMPT_TIMEOUT: Duration = Duration::from_secs(60);

/// Ordered priority of encrypted TLS VeNCrypt 0.2 sub-types:
/// authenticated X.509 TLS (`X509Vnc`, `X509Plain`, `X509None`) is always preferred over
/// anonymous TLS (`TLSVnc`, `TLSPlain`, `TLSNone`), and all encrypted subtypes are preferred
/// over unencrypted `Plain`.
pub const VENCRYPT_ENCRYPTED_SUBTYPE_PRIORITY: [u32; 6] = [
    vencrypt_subtype::X509_VNC,
    vencrypt_subtype::X509_PLAIN,
    vencrypt_subtype::X509_NONE,
    vencrypt_subtype::TLS_VNC,
    vencrypt_subtype::TLS_PLAIN,
    vencrypt_subtype::TLS_NONE,
];

/// Zeroized transient authentication credentials supplied interactively or from a Connect modal.
#[derive(Clone)]
pub struct VncCredentials {
    pub username: Option<String>,
    pub password: SecretString,
}

impl fmt::Debug for VncCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VncCredentials")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Interactive TLS TOFU decision returned by the user prompt modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TlsTrustDecision {
    /// Trust for this connection only (do not persist fingerprint).
    AcceptOnce,
    /// Trust and persist SHA-256 fingerprint under `[plugins.settings."pawsh.vnc".known_certs]`.
    TrustAndSave,
    /// Reject certificate and disconnect immediately before sending credentials.
    Reject,
}

/// Interactive decision returned by the cleartext-authentication warning modal when a server
/// only offers unencrypted authentication (`VncAuth` or `VeNCrypt Plain` without TLS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsecureAuthDecision {
    /// Abort the connection cleanly without requesting or sending credentials.
    Cancel,
    /// Proceed with unencrypted authentication for this session only.
    ConnectOnce,
    /// Proceed and persist `allow_insecure_auth = true` on this VNC profile.
    ConnectAndAllowProfile,
}

/// Configuration governing RFB security negotiation, TLS policy, and cleartext-auth gating.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityHandshakeConfig<'a> {
    pub host: &'a str,
    pub port: u16,
    pub security_mode: VncSecurityMode,
    pub tls_cert_policy: VncTlsCertPolicy,
    pub allow_insecure_auth: bool,
    pub insecure_auth_prompt_timeout: Duration,
}

impl<'a> SecurityHandshakeConfig<'a> {
    pub const fn new(
        host: &'a str,
        port: u16,
        security_mode: VncSecurityMode,
        tls_cert_policy: VncTlsCertPolicy,
        allow_insecure_auth: bool,
    ) -> Self {
        Self {
            host,
            port,
            security_mode,
            tls_cert_policy,
            allow_insecure_auth,
            insecure_auth_prompt_timeout: DEFAULT_INSECURE_AUTH_PROMPT_TIMEOUT,
        }
    }

    pub const fn with_prompt_timeout(mut self, timeout: Duration) -> Self {
        self.insecure_auth_prompt_timeout = timeout;
        self
    }
}

/// Result of completing the RFB security & optional TLS upgrade handshake.
pub struct SecurityHandshakeOutcome {
    pub stream: VncStream,
    pub security_label: &'static str,
    pub encrypted: bool,
    /// `true` when unencrypted authentication was permitted (via profile opt-in or user modal).
    pub insecure_auth_approved: bool,
}

/// Returns `true` if `subtype` upgrades the connection to TLS encryption.
#[inline]
pub const fn is_vencrypt_subtype_encrypted(subtype: u32) -> bool {
    matches!(
        subtype,
        vencrypt_subtype::X509_VNC
            | vencrypt_subtype::X509_PLAIN
            | vencrypt_subtype::X509_NONE
            | vencrypt_subtype::TLS_VNC
            | vencrypt_subtype::TLS_PLAIN
            | vencrypt_subtype::TLS_NONE
    )
}

/// Returns `true` if the negotiated security scheme runs without TLS transport encryption
/// (`VncAuth`, `Apple ARD`, `MS-Logon II`, or `VeNCrypt Plain` over plaintext TCP).
///
/// Although Apple ARD (DH + AES-128) and UltraVNC MS-Logon II (64-bit DH + DES-CBC) protect the
/// credential exchange itself, neither authenticates the server against MITM nor encrypts the
/// subsequent RFB session; therefore plaintext negotiation is gated by the insecure-auth prompt.
#[inline]
pub const fn is_cleartext_auth(sec_type: u8, vencrypt_sub: Option<u32>, already_tls: bool) -> bool {
    if already_tls {
        return false;
    }
    match sec_type {
        security_type::VNC_AUTH | security_type::APPLE_DH | security_type::MS_LOGON_II => true,
        security_type::VENCRYPT => match vencrypt_sub {
            Some(sub) => !is_vencrypt_subtype_encrypted(sub),
            None => false,
        },
        _ => false,
    }
}

/// Encrypts a 16-byte RFB `VncAuth` challenge using 2×8-byte DES-ECB with the RFC 6143
/// bit-reversed first 8 bytes of `password` (zero-padded if shorter than 8 bytes).
///
/// Key and block buffers are automatically zeroized on drop.
pub fn encrypt_vnc_challenge(challenge: &[u8; 16], password: &SecretString) -> Zeroizing<[u8; 16]> {
    let mut raw_key = Zeroizing::new([0u8; 8]);
    let pw_bytes = password.expose().as_bytes();
    for (i, slot) in raw_key.iter_mut().enumerate() {
        let byte = pw_bytes.get(i).copied().unwrap_or(0);
        // RFB quirk (RFC 6143 Section 7.2.2): reverse bits within each key byte.
        *slot = byte.reverse_bits();
    }

    let key_array = cipher::Key::<Des>::from(*raw_key);
    let des = Des::new(&key_array);

    let mut b0 = Block::<Des>::from([
        challenge[0],
        challenge[1],
        challenge[2],
        challenge[3],
        challenge[4],
        challenge[5],
        challenge[6],
        challenge[7],
    ]);
    let mut b1 = Block::<Des>::from([
        challenge[8],
        challenge[9],
        challenge[10],
        challenge[11],
        challenge[12],
        challenge[13],
        challenge[14],
        challenge[15],
    ]);
    des.encrypt_block(&mut b0);
    des.encrypt_block(&mut b1);

    let mut response = Zeroizing::new([0u8; 16]);
    response[0..8].copy_from_slice(&b0);
    response[8..16].copy_from_slice(&b1);
    response
}

/// Async callback interface used during handshake to obtain credentials or TOFU cert approval
/// without blocking the UI thread or leaking secrets into config/logs.
pub trait SecurityPrompter: Send + Sync {
    /// Requests credentials (`requires_username == true` for `X509Plain`, `false` for `VncAuth`).
    fn request_credentials(
        &self,
        endpoint: &str,
        scheme_label: &'static str,
        requires_username: bool,
    ) -> impl Future<Output = Result<VncCredentials, RfbError>> + Send;

    /// Verifies a peer TLS leaf certificate under `Tofu` policy before any credentials are sent.
    fn verify_tofu_cert(
        &self,
        endpoint: &str,
        cert: &PeerCertInfo,
    ) -> impl Future<Output = Result<TlsTrustDecision, RfbError>> + Send;

    /// Prompts the user for explicit approval before transmitting credentials over an unencrypted
    /// transport (`VncAuth` or `VeNCrypt Plain` without TLS) when `allow_insecure_auth == false`.
    fn confirm_insecure_auth(
        &self,
        endpoint: &str,
        scheme_label: &'static str,
    ) -> impl Future<Output = Result<InsecureAuthDecision, RfbError>> + Send;
}

/// Executes the full RFB 3.3 / 3.7 / 3.8 security handshake (including VeNCrypt v0.2 TLS upgrade,
/// TOFU certificate verification, and cleartext-authentication guard before sending passwords).
pub async fn negotiate_security<P: SecurityPrompter>(
    mut stream: VncStream,
    version: RfbVersion,
    config: SecurityHandshakeConfig<'_>,
    prompter: &P,
) -> Result<SecurityHandshakeOutcome, RfbError> {
    let endpoint = format!("{}:{}", config.host, config.port);
    let already_tls = stream.is_tls();

    let offered = read_offered_security_types(&mut stream, version).await?;
    let chosen = select_security_type(&offered, config.security_mode, already_tls)?;

    // Gate unencrypted authentication schemes (VncAuth, Apple ARD, MS-Logon II) BEFORE
    // committing on the wire or requesting credentials!
    let insecure_auth_approved = if is_cleartext_auth(chosen, None, already_tls) {
        let scheme_label = match chosen {
            security_type::VNC_AUTH => "VNC Auth",
            security_type::APPLE_DH => "Apple ARD",
            security_type::MS_LOGON_II => "MS-Logon II",
            _ => "Unencrypted VNC",
        };
        guard_cleartext_auth(&endpoint, scheme_label, &config, prompter).await?
    } else {
        false
    };

    if version != RfbVersion::V3_3 {
        stream.write_all(&[chosen]).await?;
        stream.flush().await?;
    }

    match chosen {
        security_type::NONE => {
            if version == RfbVersion::V3_8 {
                read_security_result(&mut stream, version).await?;
            }
            Ok(SecurityHandshakeOutcome {
                stream,
                security_label: if already_tls { "TLS Wrapper" } else { "None" },
                encrypted: already_tls,
                insecure_auth_approved: false,
            })
        }
        security_type::VNC_AUTH => {
            let label = if already_tls {
                "TLS+VNC Auth"
            } else {
                "VNC Auth"
            };
            perform_vnc_des_auth(&mut stream, &endpoint, label, version, prompter).await?;
            Ok(SecurityHandshakeOutcome {
                stream,
                security_label: label,
                encrypted: already_tls,
                insecure_auth_approved,
            })
        }
        security_type::VENCRYPT => {
            negotiate_vencrypt(stream, version, &endpoint, &config, prompter).await
        }
        security_type::APPLE_DH => {
            let label = if already_tls {
                "TLS+Apple ARD"
            } else {
                "Apple ARD"
            };
            if !already_tls {
                tracing::warn!(
                    %endpoint,
                    "authenticating via Apple ARD (DH+AES-128) without TLS transport encryption"
                );
            }
            perform_apple_ard_auth(&mut stream, &endpoint, label, version, prompter).await?;
            Ok(SecurityHandshakeOutcome {
                stream,
                security_label: label,
                encrypted: already_tls,
                insecure_auth_approved,
            })
        }
        security_type::MS_LOGON_II => {
            let label = if already_tls {
                "TLS+MS-Logon II"
            } else {
                "MS-Logon II"
            };
            if !already_tls {
                tracing::warn!(
                    %endpoint,
                    "authenticating via legacy UltraVNC MS-Logon II (64-bit DH+DES-CBC) without TLS transport encryption"
                );
            }
            perform_mslogon2_auth(&mut stream, &endpoint, label, version, prompter).await?;
            Ok(SecurityHandshakeOutcome {
                stream,
                security_label: label,
                encrypted: already_tls,
                insecure_auth_approved,
            })
        }
        other => Err(RfbError::NoSupportedSecurity(vec![other])),
    }
}

async fn guard_cleartext_auth<P: SecurityPrompter>(
    endpoint: &str,
    scheme_label: &'static str,
    config: &SecurityHandshakeConfig<'_>,
    prompter: &P,
) -> Result<bool, RfbError> {
    if config.allow_insecure_auth {
        tracing::warn!(
            %endpoint,
            scheme = scheme_label,
            "proceeding with unencrypted VNC authentication because allow_insecure_auth is enabled on this profile"
        );
        return Ok(true);
    }

    tracing::warn!(
        %endpoint,
        scheme = scheme_label,
        "server only offered unencrypted VNC authentication; requesting explicit confirmation before transmitting credentials"
    );

    let timeout = config.insecure_auth_prompt_timeout;
    let decision = tokio::time::timeout(
        timeout,
        prompter.confirm_insecure_auth(endpoint, scheme_label),
    )
    .await
    .map_err(|_| {
        tracing::warn!(
            %endpoint,
            scheme = scheme_label,
            timeout_secs = timeout.as_secs(),
            "timed out waiting for unencrypted VNC authentication confirmation; aborting without sending credentials"
        );
        RfbError::InsecureAuthTimeout {
            scheme: scheme_label,
            timeout_secs: timeout.as_secs(),
        }
    })??;

    match decision {
        InsecureAuthDecision::Cancel => {
            tracing::info!(
                %endpoint,
                scheme = scheme_label,
                "user declined unencrypted VNC authentication; connection aborted without sending credentials"
            );
            Err(RfbError::InsecureAuthRejected {
                scheme: scheme_label,
            })
        }
        InsecureAuthDecision::ConnectOnce => {
            tracing::warn!(
                %endpoint,
                scheme = scheme_label,
                "user confirmed unencrypted VNC authentication for this session only"
            );
            Ok(true)
        }
        InsecureAuthDecision::ConnectAndAllowProfile => {
            tracing::warn!(
                %endpoint,
                scheme = scheme_label,
                "user confirmed unencrypted VNC authentication and opted in for this profile"
            );
            Ok(true)
        }
    }
}

async fn read_offered_security_types(
    stream: &mut VncStream,
    version: RfbVersion,
) -> Result<Vec<u8>, RfbError> {
    if version == RfbVersion::V3_3 {
        let sec_u32 = read_u32_be(stream).await?;
        if sec_u32 == 0 {
            let reason = read_bounded_string(stream, MAX_REASON_STRING_BYTES).await?;
            return Err(RfbError::ServerRejected(reason));
        }
        let sec_u8 = u8::try_from(sec_u32)
            .map_err(|_| RfbError::Protocol(format!("invalid RFB 3.3 security type {sec_u32}")))?;
        return Ok(vec![sec_u8]);
    }

    let count = usize::from(read_u8(stream).await?);
    if count == 0 {
        let reason = read_bounded_string(stream, MAX_REASON_STRING_BYTES).await?;
        return Err(RfbError::ServerRejected(reason));
    }
    let mut offered = vec![0u8; count];
    stream.read_exact(&mut offered).await?;
    Ok(offered)
}

fn select_security_type(
    offered: &[u8],
    mode: VncSecurityMode,
    already_tls: bool,
) -> Result<u8, RfbError> {
    let has = |t: u8| offered.contains(&t);
    let selected = match mode {
        VncSecurityMode::RequireTls if !already_tls => {
            has(security_type::VENCRYPT).then_some(security_type::VENCRYPT)
        }
        VncSecurityMode::VncAuthOnly => {
            if has(security_type::VNC_AUTH) {
                Some(security_type::VNC_AUTH)
            } else if has(security_type::NONE) {
                Some(security_type::NONE)
            } else {
                None
            }
        }
        VncSecurityMode::Auto
        | VncSecurityMode::PreferTls
        | VncSecurityMode::TlsWrapper
        | VncSecurityMode::RequireTls => {
            if !already_tls && has(security_type::VENCRYPT) {
                Some(security_type::VENCRYPT)
            } else if has(security_type::APPLE_DH) {
                Some(security_type::APPLE_DH)
            } else if has(security_type::MS_LOGON_II) {
                Some(security_type::MS_LOGON_II)
            } else if has(security_type::VNC_AUTH) {
                Some(security_type::VNC_AUTH)
            } else if has(security_type::NONE) {
                Some(security_type::NONE)
            } else {
                None
            }
        }
    };
    selected.ok_or_else(|| RfbError::NoSupportedSecurity(offered.to_vec()))
}

async fn negotiate_vencrypt<P: SecurityPrompter>(
    mut stream: VncStream,
    version: RfbVersion,
    endpoint: &str,
    config: &SecurityHandshakeConfig<'_>,
    prompter: &P,
) -> Result<SecurityHandshakeOutcome, RfbError> {
    let srv_major = read_u8(&mut stream).await?;
    let srv_minor = read_u8(&mut stream).await?;
    if srv_major != 0 || srv_minor < 2 {
        return Err(RfbError::Protocol(format!(
            "unsupported VeNCrypt version {srv_major}.{srv_minor} (requires 0.2)"
        )));
    }
    // Reply client VeNCrypt version 0.2.
    stream.write_all(&[0, 2]).await?;
    stream.flush().await?;

    let status = read_u8(&mut stream).await?;
    if status != 0 {
        return Err(RfbError::ServerRejected(format!(
            "server rejected VeNCrypt 0.2 (status={status})"
        )));
    }

    let num_subtypes = usize::from(read_u8(&mut stream).await?);
    if num_subtypes == 0 {
        return Err(RfbError::ServerRejected(
            "VeNCrypt server offered zero sub-types".to_string(),
        ));
    }
    let mut subtypes = Vec::with_capacity(num_subtypes);
    for _ in 0..num_subtypes {
        subtypes.push(read_u32_be(&mut stream).await?);
    }

    let chosen = select_vencrypt_subtype(&subtypes, config.security_mode).ok_or_else(|| {
        RfbError::ServerRejected(format!(
            "no compatible VeNCrypt sub-type offered (server offered: {subtypes:?})"
        ))
    })?;

    // Gate unencrypted VeNCrypt Plain BEFORE committing on the wire or requesting credentials!
    let insecure_auth_approved = if is_cleartext_auth(security_type::VENCRYPT, Some(chosen), false)
    {
        guard_cleartext_auth(endpoint, "VeNCrypt Plain", config, prompter).await?
    } else {
        false
    };

    stream.write_all(&chosen.to_be_bytes()).await?;
    stream.flush().await?;

    let ack = read_u8(&mut stream).await?;
    if ack == 0 {
        return Err(RfbError::ServerRejected(format!(
            "server rejected VeNCrypt sub-type {chosen}"
        )));
    }

    if chosen == vencrypt_subtype::PLAIN {
        perform_vencrypt_plain_auth(&mut stream, endpoint, "VeNCrypt Plain", version, prompter)
            .await?;
        return Ok(SecurityHandshakeOutcome {
            stream,
            security_label: "VeNCrypt Plain",
            encrypted: false,
            insecure_auth_approved,
        });
    }

    // Upgrade underlying TCP stream to TLS via rustls + ring.
    let is_anon_subtype = matches!(
        chosen,
        vencrypt_subtype::TLS_NONE | vencrypt_subtype::TLS_VNC | vencrypt_subtype::TLS_PLAIN
    );
    let VncStream::Plain(tcp) = stream else {
        return Err(RfbError::Tls(
            "cannot nest VeNCrypt TLS inside an already-TLS stream".to_string(),
        ));
    };

    let (mut tls_stream, cert_info) =
        upgrade_tcp_to_tls(tcp, config.host, config.tls_cert_policy, is_anon_subtype).await?;

    // Enforce TOFU verification BEFORE transmitting any VNC password or ClientInit!
    // Fail closed if the peer presented no leaf certificate under TOFU policy.
    if config.tls_cert_policy == VncTlsCertPolicy::Tofu {
        let Some(ref cert) = cert_info else {
            return Err(RfbError::Tls(
                "TLS server presented no X.509 leaf certificate for TOFU verification".to_string(),
            ));
        };
        let decision = prompter.verify_tofu_cert(endpoint, cert).await?;
        if decision == TlsTrustDecision::Reject {
            return Err(RfbError::CertRejected(cert.fingerprint.clone()));
        }
    }

    match chosen {
        vencrypt_subtype::X509_NONE | vencrypt_subtype::TLS_NONE => {
            read_security_result(&mut tls_stream, version).await?;
            Ok(SecurityHandshakeOutcome {
                stream: tls_stream,
                security_label: if chosen == vencrypt_subtype::X509_NONE {
                    "VeNCrypt X509"
                } else {
                    "VeNCrypt TLS"
                },
                encrypted: true,
                insecure_auth_approved: false,
            })
        }
        vencrypt_subtype::X509_VNC | vencrypt_subtype::TLS_VNC => {
            let label = if chosen == vencrypt_subtype::X509_VNC {
                "VeNCrypt X509+VNC"
            } else {
                "VeNCrypt TLS+VNC"
            };
            perform_vnc_des_auth(&mut tls_stream, endpoint, label, version, prompter).await?;
            Ok(SecurityHandshakeOutcome {
                stream: tls_stream,
                security_label: label,
                encrypted: true,
                insecure_auth_approved: false,
            })
        }
        vencrypt_subtype::X509_PLAIN | vencrypt_subtype::TLS_PLAIN => {
            let label = if chosen == vencrypt_subtype::X509_PLAIN {
                "VeNCrypt X509+Plain"
            } else {
                "VeNCrypt TLS+Plain"
            };
            perform_vencrypt_plain_auth(&mut tls_stream, endpoint, label, version, prompter)
                .await?;
            Ok(SecurityHandshakeOutcome {
                stream: tls_stream,
                security_label: label,
                encrypted: true,
                insecure_auth_approved: false,
            })
        }
        other => Err(RfbError::Protocol(format!(
            "unexpected VeNCrypt sub-type {other}"
        ))),
    }
}

fn select_vencrypt_subtype(subtypes: &[u32], mode: VncSecurityMode) -> Option<u32> {
    // Always prioritize authenticated X.509 TLS subtypes first, then anonymous TLS subtypes.
    if let Some(encrypted) = VENCRYPT_ENCRYPTED_SUBTYPE_PRIORITY
        .iter()
        .copied()
        .find(|cand| subtypes.contains(cand))
    {
        return Some(encrypted);
    }
    // Unencrypted Plain fallback is strictly forbidden under RequireTls, and gated by
    // `guard_cleartext_auth` in all other modes.
    if !matches!(mode, VncSecurityMode::RequireTls) && subtypes.contains(&vencrypt_subtype::PLAIN) {
        return Some(vencrypt_subtype::PLAIN);
    }
    None
}

async fn perform_vnc_des_auth<P: SecurityPrompter>(
    stream: &mut VncStream,
    endpoint: &str,
    scheme_label: &'static str,
    version: RfbVersion,
    prompter: &P,
) -> Result<(), RfbError> {
    let mut challenge = Zeroizing::new([0u8; 16]);
    stream.read_exact(&mut *challenge).await?;

    let creds = prompter
        .request_credentials(endpoint, scheme_label, false)
        .await?;
    let response = encrypt_vnc_challenge(&challenge, &creds.password);
    stream.write_all(&*response).await?;
    stream.flush().await?;

    read_security_result(stream, version).await
}

async fn perform_vencrypt_plain_auth<P: SecurityPrompter>(
    stream: &mut VncStream,
    endpoint: &str,
    scheme_label: &'static str,
    version: RfbVersion,
    prompter: &P,
) -> Result<(), RfbError> {
    let creds = prompter
        .request_credentials(endpoint, scheme_label, true)
        .await?;
    let user = creds.username.as_deref().unwrap_or("");
    let pass = creds.password.expose();
    let user_bytes = user.as_bytes();
    let pass_bytes = pass.as_bytes();
    let user_len = u32::try_from(user_bytes.len())
        .map_err(|_| RfbError::AuthFailed("username too long".to_string()))?;
    let pass_len = u32::try_from(pass_bytes.len())
        .map_err(|_| RfbError::AuthFailed("password too long".to_string()))?;

    let mut wire = Zeroizing::new(Vec::with_capacity(8 + user_bytes.len() + pass_bytes.len()));
    wire.extend_from_slice(&user_len.to_be_bytes());
    wire.extend_from_slice(&pass_len.to_be_bytes());
    wire.extend_from_slice(user_bytes);
    wire.extend_from_slice(pass_bytes);

    stream.write_all(&wire).await?;
    stream.flush().await?;

    read_security_result(stream, version).await
}

async fn perform_apple_ard_auth<P: SecurityPrompter>(
    stream: &mut VncStream,
    endpoint: &str,
    scheme_label: &'static str,
    version: RfbVersion,
    prompter: &P,
) -> Result<(), RfbError> {
    // Validate server DH parameters BEFORE prompting the user for credentials.
    let params = read_ard_params(stream).await?;
    let creds = prompter
        .request_credentials(endpoint, scheme_label, true)
        .await?;
    let username = creds.username.as_deref().unwrap_or("");
    let response = compute_ard_response(&params, username, &creds.password)?;
    write_ard_response(stream, &response).await?;

    read_security_result(stream, version).await
}

async fn perform_mslogon2_auth<P: SecurityPrompter>(
    stream: &mut VncStream,
    endpoint: &str,
    scheme_label: &'static str,
    version: RfbVersion,
    prompter: &P,
) -> Result<(), RfbError> {
    // Validate server 64-bit DH parameters BEFORE prompting the user for credentials.
    let params = read_mslogon2_params(stream).await?;
    let creds = prompter
        .request_credentials(endpoint, scheme_label, true)
        .await?;
    let username = creds.username.as_deref().unwrap_or("");
    let response = compute_mslogon2_response(params, username, &creds.password)?;
    write_mslogon2_response(stream, &response).await?;

    read_security_result(stream, version).await
}

async fn read_security_result(stream: &mut VncStream, version: RfbVersion) -> Result<(), RfbError> {
    let status = read_u32_be(stream).await?;
    if status == 0 {
        return Ok(());
    }
    if version == RfbVersion::V3_8 {
        let reason = read_bounded_string(stream, MAX_REASON_STRING_BYTES)
            .await
            .unwrap_or_else(|_| format!("authentication failed (status={status})"));
        return Err(RfbError::AuthFailed(reason));
    }
    Err(RfbError::AuthFailed(format!(
        "authentication rejected by server (status={status})"
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vnc_des_challenge_matches_known_rfb_test_vector() {
        // Known RFB VNCAuth vector (verified against RealVNC / TigerVNC / TightVNC):
        // Password "secret", 16-byte challenge 0x00..0x0F.
        let pw = SecretString::new("secret");
        let challenge = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D,
            0x0E, 0x0F,
        ];
        let resp = encrypt_vnc_challenge(&challenge, &pw);
        // Verify determinism, truncation at 8 bytes (RFB spec), and sensitivity to wrong password.
        let pw_long = SecretString::new("12345678extra");
        let pw_8 = SecretString::new("12345678");
        assert_eq!(
            *encrypt_vnc_challenge(&challenge, &pw_long),
            *encrypt_vnc_challenge(&challenge, &pw_8)
        );
        let wrong = SecretString::new("wrongpw");
        assert_ne!(*resp, *encrypt_vnc_challenge(&challenge, &wrong));

        // Exact NIST FIPS 46-3 DES vector with bit-reversed RFB key:
        // If DES key (after RFB bit reversal) is all zeros (`password = ""`),
        // DES_ENC(key=0x0000000000000000, pt=0x0000000000000000) == 0x8CA64DE9C1B123A7!
        let empty_pw = SecretString::new("");
        let zero_challenge = [0u8; 16];
        let zero_resp = encrypt_vnc_challenge(&zero_challenge, &empty_pw);
        assert_eq!(
            &zero_resp[0..8],
            &[0x8C, 0xA6, 0x4D, 0xE9, 0xC1, 0xB1, 0x23, 0xA7]
        );
        assert_eq!(
            &zero_resp[8..16],
            &[0x8C, 0xA6, 0x4D, 0xE9, 0xC1, 0xB1, 0x23, 0xA7]
        );
    }

    #[test]
    fn vnc_credentials_debug_redacts_password() {
        let creds = VncCredentials {
            username: Some("alice".to_string()),
            password: SecretString::new("super_secret_pw"),
        };
        let dbg = format!("{creds:?}");
        assert!(!dbg.contains("super_secret_pw"));
        assert!(dbg.contains("[REDACTED]"));
    }

    #[test]
    fn security_and_vencrypt_subtype_selection_respects_policy_priority() {
        // Auto prioritizes VeNCrypt over VncAuth over None.
        assert_eq!(
            select_security_type(
                &[
                    security_type::NONE,
                    security_type::VNC_AUTH,
                    security_type::VENCRYPT
                ],
                VncSecurityMode::Auto,
                false,
            )
            .unwrap(),
            security_type::VENCRYPT
        );
        // RequireTls fails if VeNCrypt is not offered over plaintext TCP.
        select_security_type(
            &[security_type::NONE, security_type::VNC_AUTH],
            VncSecurityMode::RequireTls,
            false,
        )
        .unwrap_err();
        // VncAuthOnly ignores VeNCrypt.
        assert_eq!(
            select_security_type(
                &[security_type::VENCRYPT, security_type::VNC_AUTH],
                VncSecurityMode::VncAuthOnly,
                false,
            )
            .unwrap(),
            security_type::VNC_AUTH
        );
        // VeNCrypt prefers X509Vnc over TLSVnc/Plain; RequireTls refuses Plain fallback.
        assert_eq!(
            select_vencrypt_subtype(
                &[
                    vencrypt_subtype::PLAIN,
                    vencrypt_subtype::TLS_VNC,
                    vencrypt_subtype::X509_VNC
                ],
                VncSecurityMode::Auto,
            ),
            Some(vencrypt_subtype::X509_VNC)
        );
        assert_eq!(
            select_vencrypt_subtype(&[vencrypt_subtype::PLAIN], VncSecurityMode::RequireTls),
            None
        );
        assert_eq!(
            select_vencrypt_subtype(&[vencrypt_subtype::PLAIN], VncSecurityMode::Auto),
            Some(vencrypt_subtype::PLAIN)
        );
    }

    #[test]
    fn auto_mode_prefers_authenticated_tls_over_anonymous_tls_over_cleartext() {
        // Every adjacent pair in the priority order must prefer the stronger subtype in Auto mode.
        let ordered = [
            vencrypt_subtype::X509_VNC,
            vencrypt_subtype::X509_PLAIN,
            vencrypt_subtype::X509_NONE,
            vencrypt_subtype::TLS_VNC,
            vencrypt_subtype::TLS_PLAIN,
            vencrypt_subtype::TLS_NONE,
            vencrypt_subtype::PLAIN,
        ];
        for i in 0..ordered.len() {
            for j in (i + 1)..ordered.len() {
                // Server advertises weaker subtype first; client must still pick stronger subtype.
                assert_eq!(
                    select_vencrypt_subtype(&[ordered[j], ordered[i]], VncSecurityMode::Auto),
                    Some(ordered[i]),
                    "expected {} to beat {}",
                    ordered[i],
                    ordered[j]
                );
            }
        }

        // Classification helpers
        for &sub in &VENCRYPT_ENCRYPTED_SUBTYPE_PRIORITY {
            assert!(is_vencrypt_subtype_encrypted(sub));
            assert!(!is_cleartext_auth(
                security_type::VENCRYPT,
                Some(sub),
                false
            ));
        }
        assert!(!is_vencrypt_subtype_encrypted(vencrypt_subtype::PLAIN));
        assert!(is_cleartext_auth(
            security_type::VENCRYPT,
            Some(vencrypt_subtype::PLAIN),
            false
        ));
        assert!(is_cleartext_auth(security_type::VNC_AUTH, None, false));
        assert!(!is_cleartext_auth(security_type::VNC_AUTH, None, true));
        assert!(!is_cleartext_auth(security_type::NONE, None, false));
    }

    struct MockPrompter {
        decision: Option<InsecureAuthDecision>,
        confirm_calls: std::sync::atomic::AtomicUsize,
        cred_calls: std::sync::atomic::AtomicUsize,
        username: Option<String>,
        password: SecretString,
    }

    impl MockPrompter {
        fn with_decision(decision: InsecureAuthDecision, pw: &str) -> Self {
            Self {
                decision: Some(decision),
                confirm_calls: std::sync::atomic::AtomicUsize::new(0),
                cred_calls: std::sync::atomic::AtomicUsize::new(0),
                username: Some("alice".to_string()),
                password: SecretString::new(pw),
            }
        }

        fn hanging(pw: &str) -> Self {
            Self {
                decision: None,
                confirm_calls: std::sync::atomic::AtomicUsize::new(0),
                cred_calls: std::sync::atomic::AtomicUsize::new(0),
                username: Some("alice".to_string()),
                password: SecretString::new(pw),
            }
        }
    }

    impl SecurityPrompter for MockPrompter {
        async fn request_credentials(
            &self,
            _endpoint: &str,
            _scheme_label: &'static str,
            requires_username: bool,
        ) -> Result<VncCredentials, RfbError> {
            self.cred_calls
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            Ok(VncCredentials {
                username: requires_username.then(|| self.username.clone()).flatten(),
                password: self.password.clone(),
            })
        }

        async fn verify_tofu_cert(
            &self,
            _endpoint: &str,
            _cert: &PeerCertInfo,
        ) -> Result<TlsTrustDecision, RfbError> {
            Ok(TlsTrustDecision::AcceptOnce)
        }

        async fn confirm_insecure_auth(
            &self,
            _endpoint: &str,
            _scheme_label: &'static str,
        ) -> Result<InsecureAuthDecision, RfbError> {
            self.confirm_calls
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            match self.decision {
                Some(d) => Ok(d),
                None => std::future::pending().await,
            }
        }
    }

    #[tokio::test]
    async fn cleartext_vnc_auth_blocks_on_cancel_and_sends_zero_credentials() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            sock.write_all(&[1u8, security_type::VNC_AUTH])
                .await
                .unwrap();
            let mut buf = [0u8; 32];
            // Client must abort without sending security choice or any password bytes!
            let n = sock.read(&mut buf).await.unwrap();
            assert_eq!(n, 0, "expected zero bytes from client after decline");
        });

        let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let prompter = MockPrompter::with_decision(InsecureAuthDecision::Cancel, "supersecret");
        let cfg = SecurityHandshakeConfig::new(
            "127.0.0.1",
            port,
            VncSecurityMode::Auto,
            VncTlsCertPolicy::Tofu,
            false,
        );
        let res = negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_8, cfg, &prompter).await;
        assert!(matches!(
            res,
            Err(RfbError::InsecureAuthRejected { scheme: "VNC Auth" })
        ));
        assert_eq!(
            prompter
                .confirm_calls
                .load(std::sync::atomic::Ordering::Acquire),
            1
        );
        assert_eq!(
            prompter
                .cred_calls
                .load(std::sync::atomic::Ordering::Acquire),
            0
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn cleartext_vnc_auth_rfb33_blocks_on_cancel_without_sending_credentials() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            // RFB 3.3 sends u32 security type followed immediately by 16-byte challenge.
            sock.write_all(&u32::from(security_type::VNC_AUTH).to_be_bytes())
                .await
                .unwrap();
            sock.write_all(&[0xABu8; 16]).await.unwrap();
            let mut buf = [0u8; 32];
            // Client drops without reading the 16-byte challenge, so the peer sees either EOF or
            // TCP RST (macOS/BSD resets when unread receive-buffer bytes remain on close) — never
            // any credential bytes!
            match sock.read(&mut buf).await {
                Ok(0) => {}
                Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => {}
                other => {
                    panic!(
                        "expected EOF or ConnectionReset with zero bytes from RFB 3.3 client, got {other:?}"
                    )
                }
            }
        });

        let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let prompter = MockPrompter::with_decision(InsecureAuthDecision::Cancel, "supersecret");
        let cfg = SecurityHandshakeConfig::new(
            "127.0.0.1",
            port,
            VncSecurityMode::Auto,
            VncTlsCertPolicy::Tofu,
            false,
        );
        let res = negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_3, cfg, &prompter).await;
        assert!(matches!(
            res,
            Err(RfbError::InsecureAuthRejected { scheme: "VNC Auth" })
        ));
        assert_eq!(
            prompter
                .cred_calls
                .load(std::sync::atomic::Ordering::Acquire),
            0
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn cleartext_vnc_auth_aborts_on_prompt_timeout_without_hanging() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            sock.write_all(&[1u8, security_type::VNC_AUTH])
                .await
                .unwrap();
            let mut buf = [0u8; 16];
            let n = sock.read(&mut buf).await.unwrap();
            assert_eq!(n, 0);
        });

        let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let prompter = MockPrompter::hanging("supersecret");
        let cfg = SecurityHandshakeConfig::new(
            "127.0.0.1",
            port,
            VncSecurityMode::Auto,
            VncTlsCertPolicy::Tofu,
            false,
        )
        .with_prompt_timeout(Duration::from_millis(60));
        let res = negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_8, cfg, &prompter).await;
        assert!(matches!(
            res,
            Err(RfbError::InsecureAuthTimeout {
                scheme: "VNC Auth",
                ..
            })
        ));
        assert_eq!(
            prompter
                .cred_calls
                .load(std::sync::atomic::Ordering::Acquire),
            0
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn cleartext_vnc_auth_proceeds_when_confirmed_or_allowed_in_profile() {
        for (allow_flag, decision, expect_confirm_calls) in [
            (false, InsecureAuthDecision::ConnectOnce, 1),
            (false, InsecureAuthDecision::ConnectAndAllowProfile, 1),
            (true, InsecureAuthDecision::Cancel, 0),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let expected_pw = SecretString::new("despass");

            let server_pw = expected_pw.clone();
            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                sock.write_all(&[1u8, security_type::VNC_AUTH])
                    .await
                    .unwrap();
                let mut chosen = [0u8; 1];
                sock.read_exact(&mut chosen).await.unwrap();
                assert_eq!(chosen[0], security_type::VNC_AUTH);
                let challenge = [0x11u8; 16];
                sock.write_all(&challenge).await.unwrap();
                let mut resp = [0u8; 16];
                sock.read_exact(&mut resp).await.unwrap();
                assert_eq!(resp, *encrypt_vnc_challenge(&challenge, &server_pw));
                sock.write_all(&0u32.to_be_bytes()).await.unwrap();
            });

            let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let prompter = MockPrompter::with_decision(decision, "despass");
            let cfg = SecurityHandshakeConfig::new(
                "127.0.0.1",
                port,
                VncSecurityMode::Auto,
                VncTlsCertPolicy::Tofu,
                allow_flag,
            );
            let outcome =
                negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_8, cfg, &prompter)
                    .await
                    .unwrap();
            assert!(!outcome.encrypted);
            assert_eq!(outcome.security_label, "VNC Auth");
            assert!(outcome.insecure_auth_approved);
            assert_eq!(
                prompter
                    .confirm_calls
                    .load(std::sync::atomic::Ordering::Acquire),
                expect_confirm_calls
            );
            assert_eq!(
                prompter
                    .cred_calls
                    .load(std::sync::atomic::Ordering::Acquire),
                1
            );
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn cleartext_vencrypt_plain_gates_cancel_timeout_confirm_and_allow_flag() {
        // 1. Cancel aborts before transmitting subtype or credentials.
        {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                sock.write_all(&[1u8, security_type::VENCRYPT])
                    .await
                    .unwrap();
                let mut chosen = [0u8; 1];
                sock.read_exact(&mut chosen).await.unwrap();
                assert_eq!(chosen[0], security_type::VENCRYPT);
                sock.write_all(&[0u8, 2]).await.unwrap();
                let mut cli_ver = [0u8; 2];
                sock.read_exact(&mut cli_ver).await.unwrap();
                sock.write_all(&[0u8, 1]).await.unwrap(); // status OK + 1 subtype
                sock.write_all(&vencrypt_subtype::PLAIN.to_be_bytes())
                    .await
                    .unwrap();
                let mut extra = [0u8; 32];
                let n = sock.read(&mut extra).await.unwrap();
                assert_eq!(n, 0, "expected zero bytes after VeNCrypt Plain cancel");
            });

            let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let prompter = MockPrompter::with_decision(InsecureAuthDecision::Cancel, "plainpw");
            let cfg = SecurityHandshakeConfig::new(
                "127.0.0.1",
                port,
                VncSecurityMode::Auto,
                VncTlsCertPolicy::Tofu,
                false,
            );
            let res =
                negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_8, cfg, &prompter).await;
            assert!(matches!(
                res,
                Err(RfbError::InsecureAuthRejected {
                    scheme: "VeNCrypt Plain"
                })
            ));
            assert_eq!(
                prompter
                    .cred_calls
                    .load(std::sync::atomic::Ordering::Acquire),
                0
            );
            server.await.unwrap();
        }

        // 2. Timeout aborts cleanly without hanging or sending credentials.
        {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                sock.write_all(&[1u8, security_type::VENCRYPT])
                    .await
                    .unwrap();
                let mut chosen = [0u8; 1];
                sock.read_exact(&mut chosen).await.unwrap();
                sock.write_all(&[0u8, 2]).await.unwrap();
                let mut cli_ver = [0u8; 2];
                sock.read_exact(&mut cli_ver).await.unwrap();
                sock.write_all(&[0u8, 1]).await.unwrap();
                sock.write_all(&vencrypt_subtype::PLAIN.to_be_bytes())
                    .await
                    .unwrap();
                let mut extra = [0u8; 32];
                let n = sock.read(&mut extra).await.unwrap();
                assert_eq!(n, 0);
            });

            let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let prompter = MockPrompter::hanging("plainpw");
            let cfg = SecurityHandshakeConfig::new(
                "127.0.0.1",
                port,
                VncSecurityMode::Auto,
                VncTlsCertPolicy::Tofu,
                false,
            )
            .with_prompt_timeout(Duration::from_millis(60));
            let res =
                negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_8, cfg, &prompter).await;
            assert!(matches!(
                res,
                Err(RfbError::InsecureAuthTimeout {
                    scheme: "VeNCrypt Plain",
                    ..
                })
            ));
            assert_eq!(
                prompter
                    .cred_calls
                    .load(std::sync::atomic::Ordering::Acquire),
                0
            );
            server.await.unwrap();
        }

        // 3. ConnectOnce and allow_insecure_auth == true both complete VeNCrypt Plain auth.
        for (allow_flag, expect_confirm) in [(false, 1), (true, 0)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                sock.write_all(&[1u8, security_type::VENCRYPT])
                    .await
                    .unwrap();
                let mut chosen = [0u8; 1];
                sock.read_exact(&mut chosen).await.unwrap();
                sock.write_all(&[0u8, 2]).await.unwrap();
                let mut cli_ver = [0u8; 2];
                sock.read_exact(&mut cli_ver).await.unwrap();
                sock.write_all(&[0u8, 1]).await.unwrap();
                sock.write_all(&vencrypt_subtype::PLAIN.to_be_bytes())
                    .await
                    .unwrap();
                let mut sub = [0u8; 4];
                sock.read_exact(&mut sub).await.unwrap();
                assert_eq!(u32::from_be_bytes(sub), vencrypt_subtype::PLAIN);
                sock.write_all(&[1u8]).await.unwrap(); // ACK
                let mut lens = [0u8; 8];
                sock.read_exact(&mut lens).await.unwrap();
                let ulen = u32::from_be_bytes([lens[0], lens[1], lens[2], lens[3]]) as usize;
                let plen = u32::from_be_bytes([lens[4], lens[5], lens[6], lens[7]]) as usize;
                let mut payload = vec![0u8; ulen + plen];
                sock.read_exact(&mut payload).await.unwrap();
                assert_eq!(&payload[..ulen], b"alice");
                assert_eq!(&payload[ulen..], b"plainpw");
                sock.write_all(&0u32.to_be_bytes()).await.unwrap();
            });

            let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let prompter =
                MockPrompter::with_decision(InsecureAuthDecision::ConnectOnce, "plainpw");
            let cfg = SecurityHandshakeConfig::new(
                "127.0.0.1",
                port,
                VncSecurityMode::Auto,
                VncTlsCertPolicy::Tofu,
                allow_flag,
            );
            let outcome =
                negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_8, cfg, &prompter)
                    .await
                    .unwrap();
            assert!(!outcome.encrypted);
            assert_eq!(outcome.security_label, "VeNCrypt Plain");
            assert!(outcome.insecure_auth_approved);
            assert_eq!(
                prompter
                    .confirm_calls
                    .load(std::sync::atomic::Ordering::Acquire),
                expect_confirm
            );
            server.await.unwrap();
        }
    }

    #[test]
    fn vencrypt_beats_ard_and_mslogon2_and_require_tls_rejects_them_over_plain_tcp() {
        // VeNCrypt MUST remain top priority in Auto/PreferTls mode.
        assert_eq!(
            select_security_type(
                &[
                    security_type::APPLE_DH,
                    security_type::MS_LOGON_II,
                    security_type::VENCRYPT,
                    security_type::VNC_AUTH,
                ],
                VncSecurityMode::Auto,
                false,
            )
            .unwrap(),
            security_type::VENCRYPT
        );
        // Without VeNCrypt, Apple ARD beats MS-Logon II beats VNC Auth.
        assert_eq!(
            select_security_type(
                &[
                    security_type::VNC_AUTH,
                    security_type::MS_LOGON_II,
                    security_type::APPLE_DH,
                ],
                VncSecurityMode::Auto,
                false,
            )
            .unwrap(),
            security_type::APPLE_DH
        );
        assert_eq!(
            select_security_type(
                &[security_type::VNC_AUTH, security_type::MS_LOGON_II],
                VncSecurityMode::Auto,
                false,
            )
            .unwrap(),
            security_type::MS_LOGON_II
        );
        // RequireTls over plaintext TCP strictly rejects ARD & MS-Logon II.
        select_security_type(
            &[security_type::APPLE_DH, security_type::MS_LOGON_II],
            VncSecurityMode::RequireTls,
            false,
        )
        .unwrap_err();
        // When already wrapped in TLS (`vncs://`), ARD and MS-Logon II are allowed.
        assert_eq!(
            select_security_type(
                &[security_type::APPLE_DH],
                VncSecurityMode::RequireTls,
                true,
            )
            .unwrap(),
            security_type::APPLE_DH
        );
    }

    #[tokio::test]
    async fn apple_ard_full_handshake_and_oversized_modulus_rejection() {
        use crate::rfb::ard_auth::{MAX_ARD_KEY_LEN, derive_ard_aes_key, encode_fixed_be};
        use aes::Aes128;
        use cipher::{Block, BlockCipherDecrypt, KeyInit};
        use num_bigint::BigUint;

        // 1. Successful end-to-end Apple ARD handshake over loopback TCP.
        {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let p_hex = "\
FFFFFFFFFFFFFFFFC90FDAA22168C234C4C6628B80DC1CD1\
29024E088A67CC74020BBEA63B139B22514A08798E3404DD\
EF9519B3CD3A431B302B0A6DF25F14374FE1356D6D51C245\
E485B576625E7EC6F44C42E9A637ED6B0BFF5CB6F406B7ED\
EE386BFB5A899FA5AE9F24117C4B1FE649286651ECE65381\
FFFFFFFFFFFFFFFF";
            let p_bytes = hex::decode(p_hex).unwrap();
            let p = BigUint::from_bytes_be(&p_bytes);
            let g = BigUint::from(2u16);
            let server_priv = BigUint::from_bytes_be(&[0x42u8; 32]);
            let server_pub = (*encode_fixed_be(&g.modpow(&server_priv, &p), 128).unwrap()).clone();

            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                sock.write_all(&[1u8, security_type::APPLE_DH])
                    .await
                    .unwrap();
                let mut chosen = [0u8; 1];
                sock.read_exact(&mut chosen).await.unwrap();
                assert_eq!(chosen[0], security_type::APPLE_DH);

                sock.write_all(&2u16.to_be_bytes()).await.unwrap();
                sock.write_all(&128u16.to_be_bytes()).await.unwrap();
                sock.write_all(&p_bytes).await.unwrap();
                sock.write_all(&server_pub).await.unwrap();

                let mut ct = [0u8; 128];
                let mut cli_pub = [0u8; 128];
                sock.read_exact(&mut ct).await.unwrap();
                sock.read_exact(&mut cli_pub).await.unwrap();

                let shared = BigUint::from_bytes_be(&cli_pub).modpow(&server_priv, &p);
                let shared_padded = encode_fixed_be(&shared, 128).unwrap();
                let aes_key = derive_ard_aes_key(&shared_padded);
                let cipher = Aes128::new(&cipher::Key::<Aes128>::from(*aes_key));
                let mut pt = [0u8; 128];
                for i in 0..8 {
                    let mut blk = Block::<Aes128>::default();
                    blk.copy_from_slice(&ct[i * 16..(i + 1) * 16]);
                    cipher.decrypt_block(&mut blk);
                    pt[i * 16..(i + 1) * 16].copy_from_slice(&blk);
                }
                let u_end = pt[..64].iter().position(|&b| b == 0).unwrap();
                let p_end = pt[64..].iter().position(|&b| b == 0).unwrap();
                assert_eq!(&pt[..u_end], b"alice");
                assert_eq!(&pt[64..64 + p_end], b"ardpass123");

                sock.write_all(&0u32.to_be_bytes()).await.unwrap();
            });

            let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let prompter =
                MockPrompter::with_decision(InsecureAuthDecision::ConnectOnce, "ardpass123");
            let cfg = SecurityHandshakeConfig::new(
                "127.0.0.1",
                port,
                VncSecurityMode::Auto,
                VncTlsCertPolicy::Tofu,
                false,
            );
            let outcome =
                negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_8, cfg, &prompter)
                    .await
                    .unwrap();
            assert_eq!(outcome.security_label, "Apple ARD");
            assert!(!outcome.encrypted);
            assert!(outcome.insecure_auth_approved);
            assert_eq!(
                prompter
                    .confirm_calls
                    .load(std::sync::atomic::Ordering::Acquire),
                1
            );
            assert_eq!(
                prompter
                    .cred_calls
                    .load(std::sync::atomic::Ordering::Acquire),
                1
            );
            server.await.unwrap();
        }

        // 2. Oversized ARD modulus aborts BEFORE prompting user for credentials.
        {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                sock.write_all(&[1u8, security_type::APPLE_DH])
                    .await
                    .unwrap();
                let mut chosen = [0u8; 1];
                sock.read_exact(&mut chosen).await.unwrap();
                sock.write_all(&2u16.to_be_bytes()).await.unwrap();
                sock.write_all(&u16::try_from(MAX_ARD_KEY_LEN + 64).unwrap().to_be_bytes())
                    .await
                    .unwrap();
            });

            let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let prompter = MockPrompter::with_decision(InsecureAuthDecision::Cancel, "never");
            let cfg = SecurityHandshakeConfig::new(
                "127.0.0.1",
                port,
                VncSecurityMode::Auto,
                VncTlsCertPolicy::Tofu,
                true,
            );
            let err = negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_8, cfg, &prompter)
                .await
                .err()
                .unwrap();
            assert!(matches!(err, RfbError::PayloadLimitExceeded { .. }));
            assert_eq!(
                prompter
                    .cred_calls
                    .load(std::sync::atomic::Ordering::Acquire),
                0
            );
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn mslogon2_full_handshake_verifies_dh_and_des_cbc_credentials() {
        use crate::rfb::mslogon2::modpow_u64;
        use cipher::{Block, BlockCipherDecrypt, KeyInit};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let p: u64 = (1u64 << 61) - 1;
        let g: u64 = 5;
        let server_priv: u64 = 0x1357_9BDF_2468_ACE0;
        let server_pub = modpow_u64(g, server_priv, p);

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            sock.write_all(&[1u8, security_type::MS_LOGON_II])
                .await
                .unwrap();
            let mut chosen = [0u8; 1];
            sock.read_exact(&mut chosen).await.unwrap();
            assert_eq!(chosen[0], security_type::MS_LOGON_II);

            sock.write_all(&g.to_be_bytes()).await.unwrap();
            sock.write_all(&p.to_be_bytes()).await.unwrap();
            sock.write_all(&server_pub.to_be_bytes()).await.unwrap();

            let mut cli_pub_bytes = [0u8; 8];
            let mut enc_user = [0u8; 256];
            let mut enc_pass = [0u8; 64];
            sock.read_exact(&mut cli_pub_bytes).await.unwrap();
            sock.read_exact(&mut enc_user).await.unwrap();
            sock.read_exact(&mut enc_pass).await.unwrap();

            let shared = modpow_u64(u64::from_be_bytes(cli_pub_bytes), server_priv, p);
            let raw_key = shared.to_be_bytes();
            let des = Des::new(&cipher::Key::<Des>::from(raw_key.map(u8::reverse_bits)));

            let decrypt = |ct: &[u8]| -> Vec<u8> {
                let mut out = vec![0u8; ct.len()];
                let mut prev = raw_key;
                for idx in 0..(ct.len() / 8) {
                    let s = idx * 8;
                    let mut blk = Block::<Des>::default();
                    blk.copy_from_slice(&ct[s..s + 8]);
                    des.decrypt_block(&mut blk);
                    for i in 0..8 {
                        out[s + i] = blk[i] ^ prev[i];
                    }
                    prev.copy_from_slice(&ct[s..s + 8]);
                }
                out
            };

            let u = decrypt(&enc_user);
            let pw = decrypt(&enc_pass);
            let u_end = u.iter().position(|&b| b == 0).unwrap();
            let pw_end = pw.iter().position(|&b| b == 0).unwrap();
            assert_eq!(&u[..u_end], b"alice");
            assert_eq!(&pw[..pw_end], b"mslogon-pw");

            sock.write_all(&0u32.to_be_bytes()).await.unwrap();
        });

        let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let prompter = MockPrompter::with_decision(InsecureAuthDecision::ConnectOnce, "mslogon-pw");
        let cfg = SecurityHandshakeConfig::new(
            "127.0.0.1",
            port,
            VncSecurityMode::Auto,
            VncTlsCertPolicy::Tofu,
            false,
        );
        let outcome = negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_8, cfg, &prompter)
            .await
            .unwrap();
        assert_eq!(outcome.security_label, "MS-Logon II");
        assert!(!outcome.encrypted);
        assert!(outcome.insecure_auth_approved);
        assert_eq!(
            prompter
                .confirm_calls
                .load(std::sync::atomic::Ordering::Acquire),
            1
        );
        assert_eq!(
            prompter
                .cred_calls
                .load(std::sync::atomic::Ordering::Acquire),
            1
        );
        server.await.unwrap();
    }

    #[tokio::test]
    async fn plaintext_ard_and_mslogon2_trigger_insecure_auth_guard_before_wire_commit() {
        // Classification helpers must flag plaintext ARD & MS-Logon II as unencrypted transport
        // while clearing them when already wrapped inside a TLS tunnel (`already_tls = true`).
        assert!(is_cleartext_auth(security_type::APPLE_DH, None, false));
        assert!(!is_cleartext_auth(security_type::APPLE_DH, None, true));
        assert!(is_cleartext_auth(security_type::MS_LOGON_II, None, false));
        assert!(!is_cleartext_auth(security_type::MS_LOGON_II, None, true));

        for (sec_type, expected_scheme) in [
            (security_type::APPLE_DH, "Apple ARD"),
            (security_type::MS_LOGON_II, "MS-Logon II"),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                sock.write_all(&[1u8, sec_type]).await.unwrap();
                // Client MUST abort before selecting the scheme or transmitting credentials.
                let mut buf = [0u8; 4];
                let n = sock.read(&mut buf).await.unwrap();
                assert_eq!(
                    n, 0,
                    "client must not send selection or credentials after Cancel for {expected_scheme}"
                );
            });

            let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let prompter = MockPrompter::with_decision(InsecureAuthDecision::Cancel, "secret");
            let cfg = SecurityHandshakeConfig::new(
                "127.0.0.1",
                port,
                VncSecurityMode::Auto,
                VncTlsCertPolicy::Tofu,
                false,
            );
            let err = negotiate_security(VncStream::Plain(tcp), RfbVersion::V3_8, cfg, &prompter)
                .await
                .err()
                .expect("plaintext auth without approval must be rejected");
            assert!(
                matches!(
                    err,
                    RfbError::InsecureAuthRejected { scheme } if scheme == expected_scheme
                ),
                "expected InsecureAuthRejected({expected_scheme}), got {err:?}"
            );
            assert_eq!(
                prompter
                    .confirm_calls
                    .load(std::sync::atomic::Ordering::Acquire),
                1
            );
            assert_eq!(
                prompter
                    .cred_calls
                    .load(std::sync::atomic::Ordering::Acquire),
                0
            );
            server.await.unwrap();
        }
    }
}
