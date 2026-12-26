//! Pure-Rust TLS upgrade and certificate verification (`Strict` / `TOFU` / `AcceptInvalid`)
//! backed by `ironrdp-tls` (`rustls-ring`, zero OpenSSL / zero `aws-lc-sys`).

use ironrdp_tls::{CertificateValidation, NegotiatedTls, TlsStream};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncWrite};

/// Error produced by [`upgrade_rdp_tls_nonblocking`] distinguishing interactive TOFU prompts
/// from transport or cryptographic TLS failures (never blocking a Tokio thread).
#[derive(Debug, Error)]
pub enum RdpTlsError {
    #[error("server certificate requires interactive TOFU verification")]
    PromptRequired(Box<TlsCertPromptInfo>),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// User decision returned by an interactive TOFU certificate verification prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TlsTrustDecision {
    /// Reject the TLS handshake immediately.
    Reject,
    /// Accept the presented certificate for this single session only.
    TrustOnce,
    /// Accept and persist the SHA-256 leaf fingerprint for this endpoint.
    TrustAndSave,
}

/// Information passed to the interactive TLS verification prompt when a server certificate
/// fails OS root validation under `TOFU` mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TlsCertPromptInfo {
    pub endpoint: String,
    /// Lowercase hex SHA-256 fingerprint of the leaf X.509 DER certificate.
    pub fingerprint_sha256: String,
    /// Human-readable colon-delimited SHA-256 fingerprint (`AA:BB:...`).
    pub fingerprint_display: String,
    /// Previously pinned SHA-256 fingerprint if this endpoint was already trusted (mismatch!).
    pub previous_fingerprint_display: Option<String>,
    /// True when the server presented a different certificate than the previously pinned one.
    pub is_mismatch: bool,
    /// Rustls validation error summary.
    pub validation_error: String,
}

/// Result of a successful TLS upgrade over the RDP TCP socket.
pub struct TlsUpgradeOutcome<S> {
    pub stream: TlsStream<S>,
    pub server_public_key: Vec<u8>,
    pub negotiated: NegotiatedTls,
    pub leaf_fingerprint_sha256: String,
    /// Populated when the user chose [`TlsTrustDecision::TrustAndSave`] during TOFU.
    pub newly_trusted_fingerprint: Option<(String, String)>,
}

/// Computes the lowercase 64-character hex SHA-256 digest of a DER-encoded X.509 certificate.
pub fn sha256_fingerprint_hex(cert_der: &[u8]) -> String {
    let digest = Sha256::digest(cert_der);
    hex::encode(digest)
}

/// Formats a 64-char hex SHA-256 digest into colon-separated uppercase pairs (`AA:BB:...`).
pub fn format_fingerprint_display(hex_digest: &str) -> String {
    let upper = hex_digest.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    let mut out = String::with_capacity(upper.len() + upper.len() / 2);
    for (idx, pair) in bytes.chunks(2).enumerate() {
        if idx > 0 {
            out.push(':');
        }
        if let Ok(s) = std::str::from_utf8(pair) {
            out.push_str(s);
        }
    }
    out
}

/// Evaluates a leaf certificate under TOFU rules given an optional previously pinned hex digest
/// and a synchronous prompt callback invoked only on first-seen or mismatched certificates.
pub fn evaluate_tofu_decision<F>(
    endpoint: &str,
    cert_der: &[u8],
    validation_error: &str,
    pinned_fingerprint_hex: Option<&str>,
    prompt_user: F,
) -> (TlsTrustDecision, String)
where
    F: FnOnce(TlsCertPromptInfo) -> TlsTrustDecision,
{
    let fp_hex = sha256_fingerprint_hex(cert_der);
    if let Some(pinned) = pinned_fingerprint_hex
        && pinned.eq_ignore_ascii_case(&fp_hex)
    {
        return (TlsTrustDecision::TrustOnce, fp_hex);
    }

    let prev_display = pinned_fingerprint_hex.map(format_fingerprint_display);
    let info = TlsCertPromptInfo {
        endpoint: endpoint.to_string(),
        fingerprint_display: format_fingerprint_display(&fp_hex),
        fingerprint_sha256: fp_hex.clone(),
        is_mismatch: prev_display.is_some(),
        previous_fingerprint_display: prev_display,
        validation_error: validation_error.to_string(),
    };
    let decision = prompt_user(info);
    (decision, fp_hex)
}

/// Performs a non-blocking async pure-Rust (`rustls` + `ring`) TLS upgrade using `policy`.
///
/// Under [`crate::config::RdpTlsCertPolicy::Tofu`], if the server certificate fails OS CA
/// validation and does not match `pinned_fingerprint_hex`, the rustls callback captures
/// [`TlsCertPromptInfo`] and rejects immediately without blocking any thread, returning
/// [`RdpTlsError::PromptRequired`] so the async supervisor can present an async `oneshot` prompt
/// with timeout & cancellation support.
pub fn upgrade_rdp_tls_nonblocking<S>(
    stream: S,
    server_name: String,
    endpoint: String,
    policy: crate::config::RdpTlsCertPolicy,
    pinned_fingerprint_hex: Option<String>,
) -> Pin<Box<dyn Future<Output = Result<TlsUpgradeOutcome<S>, RdpTlsError>> + Send>>
where
    S: Unpin + AsyncRead + AsyncWrite + Send + 'static,
{
    Box::pin(async move {
        upgrade_rdp_tls_nonblocking_inner(
            stream,
            server_name,
            endpoint,
            policy,
            pinned_fingerprint_hex,
        )
        .await
    })
}

async fn upgrade_rdp_tls_nonblocking_inner<S>(
    stream: S,
    server_name: String,
    endpoint: String,
    policy: crate::config::RdpTlsCertPolicy,
    pinned_fingerprint_hex: Option<String>,
) -> Result<TlsUpgradeOutcome<S>, RdpTlsError>
where
    S: Unpin + AsyncRead + AsyncWrite + Send,
{
    use crate::config::RdpTlsCertPolicy;

    let pending_prompt: Arc<Mutex<Option<TlsCertPromptInfo>>> = Arc::new(Mutex::new(None));
    let observed_fp: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let (tls_stream, cert) = match policy {
        RdpTlsCertPolicy::Strict => ironrdp_tls::upgrade_with_certificate_validation(
            stream,
            &server_name,
            CertificateValidation::Strict,
        )
        .await
        .map_err(RdpTlsError::Io)?,
        RdpTlsCertPolicy::AcceptInvalid => ironrdp_tls::upgrade_with_certificate_validation(
            stream,
            &server_name,
            CertificateValidation::DangerouslyAcceptInvalidCertificate,
        )
        .await
        .map_err(RdpTlsError::Io)?,
        RdpTlsCertPolicy::Tofu => {
            let prompt_cb = Arc::clone(&pending_prompt);
            let obs_cb = Arc::clone(&observed_fp);
            let pinned = pinned_fingerprint_hex;
            let callback: ironrdp_tls::CertificateValidationCallback =
                Arc::new(move |leaf_der, ep, err_desc| {
                    let fp_hex = sha256_fingerprint_hex(leaf_der);
                    *obs_cb.lock() = Some(fp_hex.clone());
                    if let Some(ref known) = pinned
                        && known.eq_ignore_ascii_case(&fp_hex)
                    {
                        return true;
                    }
                    let prev_display = pinned.as_deref().map(format_fingerprint_display);
                    *prompt_cb.lock() = Some(TlsCertPromptInfo {
                        endpoint: ep.to_string(),
                        fingerprint_display: format_fingerprint_display(&fp_hex),
                        fingerprint_sha256: fp_hex,
                        is_mismatch: prev_display.is_some(),
                        previous_fingerprint_display: prev_display,
                        validation_error: err_desc.to_string(),
                    });
                    // Return immediately without blocking any Tokio thread!
                    false
                });
            match ironrdp_tls::upgrade_with_certificate_validation_callback_for_endpoint(
                stream,
                &server_name,
                &endpoint,
                callback,
            )
            .await
            {
                Ok(pair) => pair,
                Err(io_err) => {
                    let captured = pending_prompt.lock().take();
                    if let Some(info) = captured {
                        return Err(RdpTlsError::PromptRequired(Box::new(info)));
                    }
                    return Err(RdpTlsError::Io(io_err));
                }
            }
        }
    };

    let server_public_key = ironrdp_tls::extract_tls_server_public_key(&cert)
        .ok_or_else(|| {
            RdpTlsError::Io(io::Error::other(
                "failed to extract TLS server public key for CredSSP",
            ))
        })?
        .to_vec();
    let negotiated = ironrdp_tls::negotiated(&tls_stream);

    let leaf_fingerprint_sha256 = observed_fp
        .lock()
        .take()
        .or_else(|| {
            tls_stream
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|certs| certs.first())
                .map(|der| sha256_fingerprint_hex(der.as_ref()))
        })
        .unwrap_or_default();

    Ok(TlsUpgradeOutcome {
        stream: tls_stream,
        server_public_key,
        negotiated,
        leaf_fingerprint_sha256,
        newly_trusted_fingerprint: None,
    })
}

/// Performs an async pure-Rust (`rustls` + `ring`) TLS upgrade using the selected policy.
pub fn upgrade_rdp_tls<S, F>(
    stream: S,
    server_name: String,
    endpoint: String,
    policy: crate::config::RdpTlsCertPolicy,
    pinned_fingerprint_hex: Option<String>,
    prompt_user: F,
) -> Pin<Box<dyn Future<Output = io::Result<TlsUpgradeOutcome<S>>> + Send>>
where
    S: Unpin + AsyncRead + AsyncWrite + Send + 'static,
    F: Fn(TlsCertPromptInfo) -> TlsTrustDecision + Send + Sync + 'static,
{
    Box::pin(async move {
        upgrade_rdp_tls_inner(
            stream,
            server_name,
            endpoint,
            policy,
            pinned_fingerprint_hex,
            prompt_user,
        )
        .await
    })
}

async fn upgrade_rdp_tls_inner<S, F>(
    stream: S,
    server_name: String,
    endpoint: String,
    policy: crate::config::RdpTlsCertPolicy,
    pinned_fingerprint_hex: Option<String>,
    prompt_user: F,
) -> io::Result<TlsUpgradeOutcome<S>>
where
    S: Unpin + AsyncRead + AsyncWrite + Send,
    F: Fn(TlsCertPromptInfo) -> TlsTrustDecision + Send + Sync + 'static,
{
    use crate::config::RdpTlsCertPolicy;
    use parking_lot::Mutex;

    let saved_fp: Arc<Mutex<Option<(String, String)>>> = Arc::new(Mutex::new(None));
    let observed_fp: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let (tls_stream, cert) = match policy {
        RdpTlsCertPolicy::Strict => {
            ironrdp_tls::upgrade_with_certificate_validation(
                stream,
                &server_name,
                CertificateValidation::Strict,
            )
            .await?
        }
        RdpTlsCertPolicy::AcceptInvalid => {
            ironrdp_tls::upgrade_with_certificate_validation(
                stream,
                &server_name,
                CertificateValidation::DangerouslyAcceptInvalidCertificate,
            )
            .await?
        }
        RdpTlsCertPolicy::Tofu => {
            let saved_cb = Arc::clone(&saved_fp);
            let obs_cb = Arc::clone(&observed_fp);
            let pinned = pinned_fingerprint_hex;
            let callback: ironrdp_tls::CertificateValidationCallback =
                Arc::new(move |leaf_der, ep, err_desc| {
                    let (decision, fp_hex) = evaluate_tofu_decision(
                        ep,
                        leaf_der,
                        err_desc,
                        pinned.as_deref(),
                        &prompt_user,
                    );
                    *obs_cb.lock() = Some(fp_hex.clone());
                    match decision {
                        TlsTrustDecision::Reject => false,
                        TlsTrustDecision::TrustOnce => true,
                        TlsTrustDecision::TrustAndSave => {
                            *saved_cb.lock() = Some((ep.to_string(), fp_hex));
                            true
                        }
                    }
                });
            ironrdp_tls::upgrade_with_certificate_validation_callback_for_endpoint(
                stream,
                &server_name,
                &endpoint,
                callback,
            )
            .await?
        }
    };

    let server_public_key = ironrdp_tls::extract_tls_server_public_key(&cert)
        .ok_or_else(|| io::Error::other("failed to extract TLS server public key for CredSSP"))?
        .to_vec();
    let negotiated = ironrdp_tls::negotiated(&tls_stream);

    // Derive leaf fingerprint from peer cert if not already recorded by callback.
    let leaf_fingerprint_sha256 = observed_fp
        .lock()
        .take()
        .or_else(|| {
            tls_stream
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|certs| certs.first())
                .map(|der| sha256_fingerprint_hex(der.as_ref()))
        })
        .unwrap_or_default();

    let newly_trusted_fingerprint = saved_fp.lock().take();

    Ok(TlsUpgradeOutcome {
        stream: tls_stream,
        server_public_key,
        negotiated,
        leaf_fingerprint_sha256,
        newly_trusted_fingerprint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_fingerprint_formats_cleanly() {
        let fp = sha256_fingerprint_hex(b"rdp-test-cert");
        assert_eq!(fp.len(), 64);
        let disp = format_fingerprint_display(&fp);
        assert_eq!(disp.split(':').count(), 32);
        assert!(disp.chars().all(|c| c.is_ascii_hexdigit() || c == ':'));
    }

    #[test]
    fn tofu_auto_accepts_pinned_match_without_prompting() {
        let cert = b"known-server-cert-der";
        let fp = sha256_fingerprint_hex(cert);
        let mut prompted = false;
        let (decision, out_fp) =
            evaluate_tofu_decision("10.0.0.5:3389", cert, "self-signed", Some(&fp), |_| {
                prompted = true;
                TlsTrustDecision::Reject
            });
        assert!(!prompted);
        assert_eq!(decision, TlsTrustDecision::TrustOnce);
        assert_eq!(out_fp, fp);
    }

    #[test]
    fn tofu_flags_mismatch_and_honors_rejection() {
        let old_fp = sha256_fingerprint_hex(b"old-cert");
        let new_cert = b"rotated-or-mitm-cert";
        let mut saw_mismatch = false;
        let (decision, _) = evaluate_tofu_decision(
            "10.0.0.5:3389",
            new_cert,
            "unknown issuer",
            Some(&old_fp),
            |info| {
                saw_mismatch = info.is_mismatch && info.previous_fingerprint_display.is_some();
                TlsTrustDecision::Reject
            },
        );
        assert!(saw_mismatch);
        assert_eq!(decision, TlsTrustDecision::Reject);
    }

    #[test]
    fn tofu_first_seen_allows_trust_and_save() {
        let cert = b"first-seen-cert";
        let mut saw_first_seen = false;
        let (decision, fp) =
            evaluate_tofu_decision("win.lan:3389", cert, "self-signed", None, |info| {
                saw_first_seen = !info.is_mismatch && info.previous_fingerprint_display.is_none();
                TlsTrustDecision::TrustAndSave
            });
        assert!(saw_first_seen);
        assert_eq!(decision, TlsTrustDecision::TrustAndSave);
        assert_eq!(fp, sha256_fingerprint_hex(cert));
    }
}
