//! Pure-Rust Kerberos / GSSAPI authentication extension hook.
//!
//! Pawsh enforces a strictly pure-Rust supply chain without native C/MIT `libkrb5` build
//! dependencies. OpenSSH `GSSAPIAuthentication` and `GSSAPIDelegateCredentials` directives are
//! parsed cleanly onto [`crate::SshProfile`] and surfaced through [`GssapiProvider`] so future
//! pure-Rust Kerberos/SSPI backends can plug into `russh`'s `authenticate_gssapi_with_mic`
//! without changing the public config or transport surface.

use pawsh_core::TransportError;

/// RFC 1964 Kerberos V5 GSSAPI mechanism OID (`1.2.840.113554.1.2.2`), DER-encoded.
pub const KRB5_MECH_OID_DER: &[u8] = &[
    0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 0x01, 0x02, 0x02,
];

/// Extensible pure-Rust provider hook for SSH `gssapi-with-mic` (RFC 4462) authentication.
pub trait GssapiProvider: Send + Sync {
    /// Returns `true` when this provider has a live Kerberos/SSPI backend available.
    fn is_available(&self) -> bool;

    /// Returns the DER-encoded GSSAPI mechanism OIDs supported by this provider.
    fn mechanism_oids(&self) -> Vec<Vec<u8>> {
        vec![KRB5_MECH_OID_DER.to_vec()]
    }

    /// Initiates a GSSAPI security context for `host` (with optional credential delegation).
    fn init_context(
        &self,
        host: &str,
        delegate_credentials: bool,
    ) -> Result<Vec<u8>, TransportError>;
}

/// Default pure-Rust stub provider returned when no pure-Rust Kerberos/SSPI backend is configured.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnsupportedGssapiProvider;

impl GssapiProvider for UnsupportedGssapiProvider {
    fn is_available(&self) -> bool {
        false
    }

    fn init_context(
        &self,
        host: &str,
        _delegate_credentials: bool,
    ) -> Result<Vec<u8>, TransportError> {
        Err(TransportError::Unsupported(format!(
            "GSSAPI/Kerberos authentication for '{host}' is not enabled in Pawsh's pure-Rust SSH build (no native libkrb5 dependency); use SSH key, OpenSSH certificate, SSH agent, or password authentication instead"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_gssapi_provider_reports_clear_pure_rust_error() {
        let provider = UnsupportedGssapiProvider;
        assert!(!provider.is_available());
        assert_eq!(provider.mechanism_oids(), vec![KRB5_MECH_OID_DER.to_vec()]);
        let err = provider
            .init_context("kdc.corp.internal", true)
            .unwrap_err();
        assert!(matches!(err, TransportError::Unsupported(_)));
        assert!(err.to_string().contains("pure-Rust"));
    }
}
