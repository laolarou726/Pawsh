//! Pure-Rust `rustls` (`ring` provider) + `tokio-rustls` TLS upgrade for VeNCrypt (`X509*`/`TLS*`)
//! and `vncs://` direct TLS wrapper connections, with `Strict`, `Tofu`, and `AcceptInvalid` policies.

use crate::config::VncTlsCertPolicy;
use crate::rfb::RfbError;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, DigitallySignedStruct, Error as RustlsError, RootCertStore, SignatureScheme,
};
use sha2::{Digest, Sha256};
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Once};
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

static RUSTLS_RING_INIT: Once = Once::new();

/// Ensures `rustls`'s pure-Rust `ring` CryptoProvider is installed once before any TLS handshake.
#[allow(
    deprecated,
    reason = "rustls ring default_provider matches Pawsh's pure-Rust workspace policy without aws-lc-sys/CMake"
)]
pub fn ensure_rustls_ring_provider() {
    RUSTLS_RING_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Unified async stream supporting plaintext TCP and `rustls` TLS upgrades seamlessly.
pub enum VncStream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl VncStream {
    #[inline]
    pub const fn is_tls(&self) -> bool {
        matches!(self, Self::Tls(_))
    }

    /// Returns the DER-encoded peer leaf certificate when this stream is TLS-encrypted.
    pub fn peer_leaf_cert_der(&self) -> Option<&[u8]> {
        match self {
            Self::Plain(_) => None,
            Self::Tls(tls) => tls
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|certs| certs.first())
                .map(AsRef::as_ref),
        }
    }

    /// Returns the negotiated TLS protocol version debug name (e.g. `"TLSv1_3"`).
    pub fn tls_version(&self) -> Option<String> {
        match self {
            Self::Plain(_) => None,
            Self::Tls(tls) => tls.get_ref().1.protocol_version().map(|v| format!("{v:?}")),
        }
    }

    /// Returns the negotiated TLS cipher suite debug name (e.g. `"TLS13_AES_256_GCM_SHA384"`).
    pub fn tls_cipher_suite(&self) -> Option<String> {
        match self {
            Self::Plain(_) => None,
            Self::Tls(tls) => tls
                .get_ref()
                .1
                .negotiated_cipher_suite()
                .map(|cs| format!("{:?}", cs.suite())),
        }
    }
}

impl AsyncRead for VncStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for VncStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut *self {
            Self::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(s) => Pin::new(s).poll_flush(cx),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

/// Extracted metadata about a peer's X.509 leaf certificate for TOFU display & persistence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerCertInfo {
    /// Colon-free lowercase hex SHA-256 fingerprint prefixed with `"SHA256:"`.
    pub fingerprint: String,
    /// Raw byte length of the DER certificate.
    pub der_len: usize,
}

/// Computes the canonical `"SHA256:<hex>"` fingerprint of a DER-encoded X.509 certificate.
pub fn cert_sha256_fingerprint(der: &[u8]) -> String {
    let digest = Sha256::digest(der);
    format!("SHA256:{}", hex::encode(digest))
}

/// Upgrades a plaintext [`TcpStream`] into a `rustls` (`ring`) [`VncStream::Tls`].
///
/// For `VncTlsCertPolicy::Strict`, validates the certificate chain against OS native root CAs
/// and hostname SANs.
/// For `VncTlsCertPolicy::Tofu` and `VncTlsCertPolicy::AcceptInvalid`, completes the encrypted
/// TLS handshake (using `ring` signature verification on the handshake transcript) and returns
/// the peer leaf certificate's [`PeerCertInfo`] so the caller can enforce TOFU verification
/// **before** sending any VNC credentials or `ClientInit` bytes!
pub async fn upgrade_tcp_to_tls(
    tcp: TcpStream,
    host: &str,
    policy: VncTlsCertPolicy,
    is_anon_vencrypt_subtype: bool,
) -> Result<(VncStream, Option<PeerCertInfo>), RfbError> {
    ensure_rustls_ring_provider();
    let config = build_client_config(policy)?;
    let connector = TlsConnector::from(Arc::new(config));

    let server_name = resolve_server_name(host)?;
    let tls_stream = connector.connect(server_name, tcp).await.map_err(|err| {
        let msg = err.to_string();
        if is_anon_vencrypt_subtype {
            RfbError::Tls(format!(
                "TLS handshake failed on anonymous VeNCrypt subtype ({msg}). \
                 Note: pure-Rust rustls omits unauthenticated ADH/AECDH cipher suites; \
                 enable X509Vnc/X509None on the VNC server or tunnel VNC over SSH."
            ))
        } else {
            RfbError::Tls(msg)
        }
    })?;

    let stream = VncStream::Tls(Box::new(tls_stream));
    let cert_info = stream.peer_leaf_cert_der().map(|der| PeerCertInfo {
        fingerprint: cert_sha256_fingerprint(der),
        der_len: der.len(),
    });
    Ok((stream, cert_info))
}

fn resolve_server_name(host: &str) -> Result<ServerName<'static>, RfbError> {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    ServerName::try_from(trimmed.to_string())
        .map_err(|_| RfbError::Tls(format!("invalid TLS server name '{trimmed}'")))
}

#[allow(
    deprecated,
    reason = "rustls ring default_provider matches Pawsh's pure-Rust workspace policy without aws-lc-sys/CMake"
)]
fn build_client_config(policy: VncTlsCertPolicy) -> Result<ClientConfig, RfbError> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(|err| RfbError::Tls(err.to_string()))?;

    match policy {
        VncTlsCertPolicy::Strict => {
            let mut roots = RootCertStore::empty();
            let native = rustls_native_certs::load_native_certs();
            for cert in native.certs {
                let _ = roots.add(cert);
            }
            if roots.is_empty() {
                return Err(RfbError::Tls(
                    "no OS root certificates available for Strict TLS verification".to_string(),
                ));
            }
            Ok(builder.with_root_certificates(roots).with_no_client_auth())
        }
        VncTlsCertPolicy::Tofu | VncTlsCertPolicy::AcceptInvalid => {
            let verifier = Arc::new(FingerprintCaptureVerifier { provider });
            Ok(builder
                .dangerous()
                .with_custom_certificate_verifier(verifier)
                .with_no_client_auth())
        }
    }
}

/// Custom `ServerCertVerifier` used for `Tofu` (verified against saved SHA-256 fingerprints +
/// interactive prompt immediately post-handshake before any credentials are transmitted) and
/// explicit `AcceptInvalid` mode. Still verifies TLS 1.2/1.3 handshake signatures via `ring`.
#[derive(Debug)]
struct FingerprintCaptureVerifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for FingerprintCaptureVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_deterministic_sha256_certificate_fingerprint() {
        let fp = cert_sha256_fingerprint(b"test-der-certificate");
        assert!(fp.starts_with("SHA256:"));
        assert_eq!(fp.len(), "SHA256:".len() + 64);
        assert_eq!(fp, cert_sha256_fingerprint(b"test-der-certificate"));
        assert_ne!(fp, cert_sha256_fingerprint(b"other-der-certificate"));
    }

    #[test]
    fn resolves_ipv4_ipv6_and_dns_server_names() {
        resolve_server_name("127.0.0.1").unwrap();
        resolve_server_name("[::1]").unwrap();
        resolve_server_name("vnc.example.com").unwrap();
        resolve_server_name("").unwrap_err();
    }
}
