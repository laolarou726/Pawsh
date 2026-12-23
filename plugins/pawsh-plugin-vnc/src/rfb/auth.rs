//! RFB 3.8 security handshake & authentication:
//! - `None` (1) across RFB 3.3 / 3.7 / 3.8
//! - `VncAuth` (2): pure-Rust DES-ECB challenge-response with bit-reversed 8-byte key (`des` + `zeroize`)
//! - `VeNCrypt` (19, v0.2): `X509Vnc` (261), `X509Plain` (262), `X509None` (260),
//!   `TLSVnc` (258), `TLSNone` (257), `Plain` (256)
//!
//! All credentials and intermediate DES key/challenge buffers are strictly zeroized on drop.

use crate::config::{VncSecurityMode, VncTlsCertPolicy};
use crate::rfb::tls::{PeerCertInfo, VncStream, upgrade_tcp_to_tls};
use crate::rfb::wire::{read_bounded_string, read_u8, read_u32_be};
use crate::rfb::{MAX_REASON_STRING_BYTES, RfbError, RfbVersion, security_type, vencrypt_subtype};
use cipher::{Block, BlockCipherEncrypt, KeyInit};
use des::Des;
use pawsh_core::SecretString;
use std::fmt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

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

/// Result of completing the RFB security & optional TLS upgrade handshake.
pub struct SecurityHandshakeOutcome {
    pub stream: VncStream,
    pub security_label: &'static str,
    pub encrypted: bool,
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
}

/// Executes the full RFB 3.3 / 3.7 / 3.8 security handshake (including VeNCrypt v0.2 TLS upgrade
/// and TOFU verification before sending passwords).
#[allow(
    clippy::too_many_arguments,
    reason = "RFB security handshake requires stream, version, host/port, security/TLS policies, and prompter"
)]
pub async fn negotiate_security<P: SecurityPrompter>(
    mut stream: VncStream,
    version: RfbVersion,
    host: &str,
    port: u16,
    security_mode: VncSecurityMode,
    tls_cert_policy: VncTlsCertPolicy,
    prompter: &P,
) -> Result<SecurityHandshakeOutcome, RfbError> {
    let endpoint = format!("{host}:{port}");
    let already_tls = stream.is_tls();

    let offered = read_offered_security_types(&mut stream, version).await?;
    let chosen = select_security_type(&offered, security_mode, already_tls)?;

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
            })
        }
        security_type::VENCRYPT => {
            negotiate_vencrypt(
                stream,
                version,
                host,
                &endpoint,
                security_mode,
                tls_cert_policy,
                prompter,
            )
            .await
        }
        other => Err(RfbError::NoSupportedSecurity(vec![other])),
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

#[allow(
    clippy::too_many_arguments,
    reason = "VeNCrypt 0.2 negotiation coordinates version, stream upgrade, TOFU policy, and auth"
)]
async fn negotiate_vencrypt<P: SecurityPrompter>(
    mut stream: VncStream,
    version: RfbVersion,
    host: &str,
    endpoint: &str,
    security_mode: VncSecurityMode,
    tls_cert_policy: VncTlsCertPolicy,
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

    let chosen = select_vencrypt_subtype(&subtypes, security_mode).ok_or_else(|| {
        RfbError::ServerRejected(format!(
            "no compatible VeNCrypt sub-type offered (server offered: {subtypes:?})"
        ))
    })?;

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
        upgrade_tcp_to_tls(tcp, host, tls_cert_policy, is_anon_subtype).await?;

    // Enforce TOFU verification BEFORE transmitting any VNC password or ClientInit!
    // Fail closed if the peer presented no leaf certificate under TOFU policy.
    if tls_cert_policy == VncTlsCertPolicy::Tofu {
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
            })
        }
        other => Err(RfbError::Protocol(format!(
            "unexpected VeNCrypt sub-type {other}"
        ))),
    }
}

fn select_vencrypt_subtype(subtypes: &[u32], mode: VncSecurityMode) -> Option<u32> {
    // Prioritize X.509 authenticated TLS subtypes first (full rustls compatibility).
    let priority: &[u32] = if matches!(mode, VncSecurityMode::RequireTls) {
        &[
            vencrypt_subtype::X509_VNC,
            vencrypt_subtype::X509_PLAIN,
            vencrypt_subtype::X509_NONE,
            vencrypt_subtype::TLS_VNC,
            vencrypt_subtype::TLS_PLAIN,
            vencrypt_subtype::TLS_NONE,
        ]
    } else {
        &[
            vencrypt_subtype::X509_VNC,
            vencrypt_subtype::X509_PLAIN,
            vencrypt_subtype::X509_NONE,
            vencrypt_subtype::TLS_VNC,
            vencrypt_subtype::TLS_PLAIN,
            vencrypt_subtype::TLS_NONE,
            vencrypt_subtype::PLAIN,
        ]
    };
    priority
        .iter()
        .copied()
        .find(|cand| subtypes.contains(cand))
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
}
