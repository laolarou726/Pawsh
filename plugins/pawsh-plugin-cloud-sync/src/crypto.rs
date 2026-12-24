//! Zero-knowledge client-side cryptography for `pawsh.cloud_sync`.
//!
//! Architecture:
//! 1. Password KDF: **Argon2id v0x13** (`m = 65536` KiB, `t = 3`, `p = 1`, 32-byte master key)
//!    with a fresh 128-bit cryptographic random salt per push (`ring::rand::SystemRandom`).
//! 2. Domain separation: **HKDF-SHA256** (`ring::hkdf`) derives independent 256-bit subkeys for
//!    remote sync vaults (`pawsh.cloud_sync.remote_vault.v1`) vs local encrypted credential vaults
//!    (`pawsh.cloud_sync.local_creds.v1`).
//! 3. Authenticated encryption: **AES-256-GCM** (`ring::aead`) with a fresh 96-bit random nonce
//!    and canonical length-prefixed **AAD** binding EVERY unencrypted header field (format, version,
//!    KDF parameters, salt, cipher, compression, device metadata, revision, scopes) so any metadata
//!    tampering or KDF downgrade fails authentication immediately.
//! 4. Compression: Gzip (`flate2`) before encryption, with a hard **16 MiB** decompression cap to
//!    prevent decompression bombs.

use crate::config::ProviderSecrets;
use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use ring::aead::{
    AES_256_GCM, Aad, Algorithm as AeadAlgorithm, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey,
};
use ring::digest::{Context as DigestContext, SHA256};
use ring::hkdf::{HKDF_SHA256, KeyType, Salt as HkdfSalt};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::Path;
use thiserror::Error;
use zeroize::Zeroizing;

pub const ENVELOPE_FORMAT: &str = "pawsh-cloud-sync";
pub const ENVELOPE_VERSION: u32 = 1;
pub const VAULT_ENVELOPE_FORMAT: &str = "pawsh-encrypted-vault";
pub const VAULT_ENVELOPE_VERSION: u32 = 2;
pub const PERSONAL_VAULT_ID: &str = "personal";
pub const PERSONAL_NAMESPACE: &str = "personal";
pub const LOCAL_CREDS_FORMAT: &str = "pawsh-cloud-sync-local-creds";
pub const LOCAL_CREDS_VERSION: u32 = 1;
pub const KDF_ARGON2ID: &str = "argon2id";
pub const CIPHER_AES_256_GCM: &str = "aes-256-gcm";
pub const CIPHER_CHACHA20_POLY1305: &str = "chacha20-poly1305";
pub const COMPRESSION_GZIP: &str = "gzip";

const HKDF_INFO_REMOTE_VAULT: &[u8] = b"pawsh.cloud_sync.remote_vault.v1";
const HKDF_INFO_LOCAL_CREDS: &[u8] = b"pawsh.cloud_sync.local_creds.v1";
const HKDF_INFO_VAULT_DEK_PREFIX: &[u8] = b"pawsh.cloud_sync.vault.dek.v2";

/// Hard upper bound on decompressed sync payload size (16 MiB) preventing zip bombs.
pub const MAX_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;
/// Minimum passphrase length accepted for zero-knowledge encryption.
pub const MIN_PASSPHRASE_LEN: usize = 8;

/// Errors returned while encrypting, decrypting, or validating sync envelopes.
#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("encryption passphrase must be at least {MIN_PASSPHRASE_LEN} characters")]
    WeakPassphrase,
    #[error("unsupported sync envelope format: {0}")]
    UnsupportedFormat(String),
    #[error("unsupported sync envelope version: {0}")]
    UnsupportedVersion(u32),
    #[error("unsupported KDF algorithm: {0}")]
    UnsupportedKdf(String),
    #[error("rejected unsafe or out-of-bounds KDF parameters")]
    UnsafeKdfParams,
    #[error("unsupported cipher: {0}")]
    UnsupportedCipher(String),
    #[error("unsupported compression algorithm: {0}")]
    UnsupportedCompression(String),
    #[error("invalid base64 or nonce/salt length")]
    InvalidEncoding,
    #[error("key derivation failed")]
    KeyDerivation,
    #[error("encryption failed")]
    EncryptionFailed,
    #[error("decryption failed (wrong passphrase or tampered ciphertext/header)")]
    DecryptionFailed,
    #[error("vault authentication failed: {0}")]
    AuthenticationFailed(String),
    #[error("payload compression failed: {0}")]
    CompressionFailed(String),
    #[error("decompressed payload exceeded 16 MiB safety limit")]
    DecompressionLimitExceeded,
    #[error("local credential vault I/O error: {0}")]
    Io(String),
}

/// Argon2id parameters stored in the envelope header and authenticated via AAD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KdfParams {
    pub m_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl KdfParams {
    /// OWASP-aligned Argon2id interactive production profile (64 MiB, 3 passes, 1 lane).
    pub const PRODUCTION: Self = Self {
        m_kib: 65_536,
        t_cost: 3,
        p_cost: 1,
    };

    /// Strong Argon2id sensitive vault profile (128 MiB, 4 passes, 2 lanes).
    pub const SENSITIVE: Self = Self {
        m_kib: 131_072,
        t_cost: 4,
        p_cost: 2,
    };

    /// Fast Argon2id parameters strictly for unit tests (never accepted by production decoder).
    #[cfg(test)]
    pub const TEST_FAST: Self = Self {
        m_kib: 1_024,
        t_cost: 1,
        p_cost: 1,
    };

    /// Validates that KDF parameters meet minimum security thresholds and safe DoS ceilings.
    pub fn validate(self) -> Result<(), CryptoError> {
        self.validate_bounds(16_384, 524_288, 2, 16, 1, 8)
    }

    fn validate_bounds(
        self,
        min_m: u32,
        max_m: u32,
        min_t: u32,
        max_t: u32,
        min_p: u32,
        max_p: u32,
    ) -> Result<(), CryptoError> {
        if self.m_kib < min_m
            || self.m_kib > max_m
            || self.t_cost < min_t
            || self.t_cost > max_t
            || self.p_cost < min_p
            || self.p_cost > max_p
        {
            return Err(CryptoError::UnsafeKdfParams);
        }
        Ok(())
    }
}

/// Unencrypted envelope metadata bound cryptographically into AES-GCM AAD.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvelopeMetadata {
    pub device_id: String,
    pub device_name: String,
    pub updated_at: String,
    pub revision: u64,
    pub scopes: Vec<String>,
}

/// Versioned zero-knowledge encrypted envelope uploaded to third-party cloud providers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedEnvelope {
    pub format: String,
    pub version: u32,
    pub kdf: String,
    pub kdf_params: KdfParams,
    pub salt_b64: String,
    pub cipher: String,
    pub nonce_b64: String,
    pub compression: String,
    pub device_id: String,
    pub device_name: String,
    pub updated_at: String,
    pub revision: u64,
    pub scopes: Vec<String>,
    pub ciphertext_b64: String,
}

impl EncryptedEnvelope {
    /// Computes a deterministic SHA-256 fingerprint over `(salt, nonce, ciphertext)` for
    /// conflict detection without decrypting or leaking any plaintext information.
    #[must_use]
    pub fn envelope_hash(&self) -> String {
        let mut ctx = DigestContext::new(&SHA256);
        ctx.update(b"pawsh-envelope-hash-v1\0");
        ctx.update(self.salt_b64.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.nonce_b64.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.ciphertext_b64.as_bytes());
        hex::encode(ctx.finish().as_ref())
    }

    fn canonical_aad(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(256);
        push_len_prefixed(&mut out, self.format.as_bytes());
        out.extend_from_slice(&self.version.to_be_bytes());
        push_len_prefixed(&mut out, self.kdf.as_bytes());
        out.extend_from_slice(&self.kdf_params.m_kib.to_be_bytes());
        out.extend_from_slice(&self.kdf_params.t_cost.to_be_bytes());
        out.extend_from_slice(&self.kdf_params.p_cost.to_be_bytes());
        push_len_prefixed(&mut out, self.salt_b64.as_bytes());
        push_len_prefixed(&mut out, self.cipher.as_bytes());
        push_len_prefixed(&mut out, self.nonce_b64.as_bytes());
        push_len_prefixed(&mut out, self.compression.as_bytes());
        push_len_prefixed(&mut out, self.device_id.as_bytes());
        push_len_prefixed(&mut out, self.device_name.as_bytes());
        push_len_prefixed(&mut out, self.updated_at.as_bytes());
        out.extend_from_slice(&self.revision.to_be_bytes());
        out.extend_from_slice(
            &u32::try_from(self.scopes.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        for scope in &self.scopes {
            push_len_prefixed(&mut out, scope.as_bytes());
        }
        out
    }
}

#[inline]
fn push_len_prefixed(buf: &mut Vec<u8>, bytes: &[u8]) {
    buf.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
    buf.extend_from_slice(bytes);
}

struct Aes256KeyType;

impl KeyType for Aes256KeyType {
    fn len(&self) -> usize {
        32
    }
}

fn derive_subkey(
    passphrase: &str,
    salt: &[u8],
    kdf_params: KdfParams,
    domain_info: &[u8],
) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    let params = Params::new(
        kdf_params.m_kib,
        kdf_params.t_cost,
        kdf_params.p_cost,
        Some(32),
    )
    .map_err(|_| CryptoError::UnsafeKdfParams)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);

    let mut master = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(passphrase.as_bytes(), salt, master.as_mut())
        .map_err(|_| CryptoError::KeyDerivation)?;

    let hkdf_salt = HkdfSalt::new(HKDF_SHA256, salt);
    let prk = hkdf_salt.extract(master.as_ref());
    let info = [domain_info];
    let okm = prk
        .expand(&info, Aes256KeyType)
        .map_err(|_| CryptoError::KeyDerivation)?;
    let mut subkey = Zeroizing::new([0u8; 32]);
    okm.fill(subkey.as_mut())
        .map_err(|_| CryptoError::KeyDerivation)?;
    Ok(subkey)
}

fn random_bytes<const N: usize>() -> Result<[u8; N], CryptoError> {
    let rng = SystemRandom::new();
    let mut out = [0u8; N];
    rng.fill(&mut out)
        .map_err(|_| CryptoError::EncryptionFailed)?;
    Ok(out)
}

fn gzip_compress(plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::default());
    enc.write_all(plaintext)
        .map_err(|e| CryptoError::CompressionFailed(e.to_string()))?;
    enc.finish()
        .map_err(|e| CryptoError::CompressionFailed(e.to_string()))
}

fn gzip_decompress_bounded(compressed: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let decoder = GzDecoder::new(compressed);
    let mut limited = decoder.take((MAX_DECOMPRESSED_BYTES as u64) + 1);
    let mut out = Zeroizing::new(Vec::new());
    limited
        .read_to_end(&mut out)
        .map_err(|_| CryptoError::DecryptionFailed)?;
    if out.len() > MAX_DECOMPRESSED_BYTES {
        return Err(CryptoError::DecompressionLimitExceeded);
    }
    Ok(out)
}

/// Validates passphrase strength before encrypting a vault.
pub fn validate_passphrase(passphrase: &str) -> Result<(), CryptoError> {
    if passphrase.chars().count() < MIN_PASSPHRASE_LEN {
        return Err(CryptoError::WeakPassphrase);
    }
    Ok(())
}

/// Compresses and encrypts `plaintext` into a versioned zero-knowledge [`EncryptedEnvelope`].
pub fn encrypt_envelope(
    plaintext: &[u8],
    passphrase: &str,
    meta: EnvelopeMetadata,
) -> Result<EncryptedEnvelope, CryptoError> {
    encrypt_envelope_with_kdf(plaintext, passphrase, meta, KdfParams::PRODUCTION)
}

pub(crate) fn encrypt_envelope_with_kdf(
    plaintext: &[u8],
    passphrase: &str,
    meta: EnvelopeMetadata,
    kdf_params: KdfParams,
) -> Result<EncryptedEnvelope, CryptoError> {
    validate_passphrase(passphrase)?;
    let salt = random_bytes::<16>()?;
    let nonce_bytes = random_bytes::<12>()?;
    let compressed = Zeroizing::new(gzip_compress(plaintext)?);

    let mut env = EncryptedEnvelope {
        format: ENVELOPE_FORMAT.to_string(),
        version: ENVELOPE_VERSION,
        kdf: KDF_ARGON2ID.to_string(),
        kdf_params,
        salt_b64: BASE64.encode(salt),
        cipher: CIPHER_AES_256_GCM.to_string(),
        nonce_b64: BASE64.encode(nonce_bytes),
        compression: COMPRESSION_GZIP.to_string(),
        device_id: meta.device_id,
        device_name: meta.device_name,
        updated_at: meta.updated_at,
        revision: meta.revision,
        scopes: meta.scopes,
        ciphertext_b64: String::new(),
    };

    let subkey = derive_subkey(passphrase, &salt, kdf_params, HKDF_INFO_REMOTE_VAULT)?;
    let unbound = UnboundKey::new(&AES_256_GCM, subkey.as_ref())
        .map_err(|_| CryptoError::EncryptionFailed)?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad_bytes = env.canonical_aad();

    let mut in_out = compressed.to_vec();
    key.seal_in_place_append_tag(nonce, Aad::from(aad_bytes.as_slice()), &mut in_out)
        .map_err(|_| CryptoError::EncryptionFailed)?;
    env.ciphertext_b64 = BASE64.encode(&in_out);
    Ok(env)
}

/// Authenticates AAD, decrypts, and decompresses an [`EncryptedEnvelope`].
pub fn decrypt_envelope(
    envelope: &EncryptedEnvelope,
    passphrase: &str,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    decrypt_envelope_inner(envelope, passphrase, true)
}

pub(crate) fn decrypt_envelope_inner(
    envelope: &EncryptedEnvelope,
    passphrase: &str,
    enforce_production_kdf: bool,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if envelope.format != ENVELOPE_FORMAT {
        return Err(CryptoError::UnsupportedFormat(envelope.format.clone()));
    }
    if envelope.version != ENVELOPE_VERSION {
        return Err(CryptoError::UnsupportedVersion(envelope.version));
    }
    if envelope.kdf != KDF_ARGON2ID {
        return Err(CryptoError::UnsupportedKdf(envelope.kdf.clone()));
    }
    if enforce_production_kdf {
        envelope.kdf_params.validate()?;
    } else {
        envelope
            .kdf_params
            .validate_bounds(256, 524_288, 1, 16, 1, 8)?;
    }
    if envelope.cipher != CIPHER_AES_256_GCM {
        return Err(CryptoError::UnsupportedCipher(envelope.cipher.clone()));
    }
    if envelope.compression != COMPRESSION_GZIP {
        return Err(CryptoError::UnsupportedCompression(
            envelope.compression.clone(),
        ));
    }

    let salt = BASE64
        .decode(&envelope.salt_b64)
        .map_err(|_| CryptoError::InvalidEncoding)?;
    if salt.len() != 16 {
        return Err(CryptoError::InvalidEncoding);
    }
    let nonce_vec = BASE64
        .decode(&envelope.nonce_b64)
        .map_err(|_| CryptoError::InvalidEncoding)?;
    let nonce_bytes: [u8; 12] = nonce_vec
        .try_into()
        .map_err(|_| CryptoError::InvalidEncoding)?;
    let mut ciphertext = BASE64
        .decode(&envelope.ciphertext_b64)
        .map_err(|_| CryptoError::InvalidEncoding)?;

    let subkey = derive_subkey(
        passphrase,
        &salt,
        envelope.kdf_params,
        HKDF_INFO_REMOTE_VAULT,
    )?;
    let unbound = UnboundKey::new(&AES_256_GCM, subkey.as_ref())
        .map_err(|_| CryptoError::DecryptionFailed)?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad_bytes = envelope.canonical_aad();

    let compressed = key
        .open_in_place(nonce, Aad::from(aad_bytes.as_slice()), &mut ciphertext)
        .map_err(|_| CryptoError::DecryptionFailed)?;

    gzip_decompress_bounded(compressed)
}

/// Supported AEAD ciphers for zero-knowledge encrypted vaults (`ring::aead`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VaultCipher {
    #[default]
    Aes256Gcm,
    ChaCha20Poly1305,
}

impl VaultCipher {
    pub const ALL: [Self; 2] = [Self::Aes256Gcm, Self::ChaCha20Poly1305];

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Aes256Gcm => CIPHER_AES_256_GCM,
            Self::ChaCha20Poly1305 => CIPHER_CHACHA20_POLY1305,
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Aes256Gcm => 0,
            Self::ChaCha20Poly1305 => 1,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::ChaCha20Poly1305,
            _ => Self::Aes256Gcm,
        }
    }

    #[inline]
    fn ring_algorithm(self) -> &'static AeadAlgorithm {
        match self {
            Self::Aes256Gcm => &AES_256_GCM,
            Self::ChaCha20Poly1305 => &CHACHA20_POLY1305,
        }
    }
}

/// Selectable Argon2id strength profile stored in user configuration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KdfProfile {
    #[default]
    Interactive,
    Sensitive,
}

impl KdfProfile {
    pub const ALL: [Self; 2] = [Self::Interactive, Self::Sensitive];

    #[inline]
    pub const fn params(self) -> KdfParams {
        match self {
            Self::Interactive => KdfParams::PRODUCTION,
            Self::Sensitive => KdfParams::SENSITIVE,
        }
    }

    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Interactive => 0,
            Self::Sensitive => 1,
        }
    }

    #[inline]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Sensitive,
            _ => Self::Interactive,
        }
    }
}

/// Context metadata cryptographically bound into Vault v2 HKDF subkey derivation and AEAD AAD.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultAadContext {
    pub vault_id: String,
    pub namespace: String,
    pub scope: String,
    pub schema_version: u32,
    pub revision_id: String,
    pub revision: u64,
    pub device_id: String,
    pub device_name: String,
    pub updated_at: String,
}

/// Version 2 zero-knowledge encrypted vault envelope using Argon2id + domain-separated
/// HKDF-SHA256 per-scope DEK + AES-256-GCM or ChaCha20-Poly1305 with strict AAD binding over
/// `(vault_id, namespace, scope, schema_version, revision_id)` and all header fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultEncryptedEnvelope {
    pub format: String,
    pub envelope_version: u32,
    pub vault_id: String,
    pub namespace: String,
    pub scope: String,
    pub schema_version: u32,
    pub revision_id: String,
    pub revision: u64,
    pub kdf: String,
    pub kdf_params: KdfParams,
    pub salt_b64: String,
    pub cipher: VaultCipher,
    pub nonce_b64: String,
    pub compression: String,
    pub device_id: String,
    pub device_name: String,
    pub updated_at: String,
    pub ciphertext_b64: String,
}

impl VaultEncryptedEnvelope {
    /// Deterministic SHA-256 fingerprint over authenticated ciphertext & identity metadata.
    #[must_use]
    pub fn envelope_hash(&self) -> String {
        let mut ctx = DigestContext::new(&SHA256);
        ctx.update(b"pawsh-vault-envelope-hash-v2\0");
        ctx.update(self.vault_id.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.namespace.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.scope.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.revision_id.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.salt_b64.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.nonce_b64.as_bytes());
        ctx.update(b"\0");
        ctx.update(self.ciphertext_b64.as_bytes());
        hex::encode(ctx.finish().as_ref())
    }

    /// Canonical length-prefixed AAD binding `(vault_id, namespace, scope, schema_version,
    /// revision_id)` and every unencrypted envelope header field.
    pub fn canonical_aad(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(320);
        push_len_prefixed(&mut out, self.format.as_bytes());
        out.extend_from_slice(&self.envelope_version.to_be_bytes());
        push_len_prefixed(&mut out, self.vault_id.as_bytes());
        push_len_prefixed(&mut out, self.namespace.as_bytes());
        push_len_prefixed(&mut out, self.scope.as_bytes());
        out.extend_from_slice(&self.schema_version.to_be_bytes());
        push_len_prefixed(&mut out, self.revision_id.as_bytes());
        out.extend_from_slice(&self.revision.to_be_bytes());
        push_len_prefixed(&mut out, self.kdf.as_bytes());
        out.extend_from_slice(&self.kdf_params.m_kib.to_be_bytes());
        out.extend_from_slice(&self.kdf_params.t_cost.to_be_bytes());
        out.extend_from_slice(&self.kdf_params.p_cost.to_be_bytes());
        push_len_prefixed(&mut out, self.salt_b64.as_bytes());
        push_len_prefixed(&mut out, self.cipher.as_str().as_bytes());
        push_len_prefixed(&mut out, self.nonce_b64.as_bytes());
        push_len_prefixed(&mut out, self.compression.as_bytes());
        push_len_prefixed(&mut out, self.device_id.as_bytes());
        push_len_prefixed(&mut out, self.device_name.as_bytes());
        push_len_prefixed(&mut out, self.updated_at.as_bytes());
        out
    }
}

/// Computes a lowercase hex SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut ctx = DigestContext::new(&SHA256);
    ctx.update(bytes);
    hex::encode(ctx.finish().as_ref())
}

/// Generates a fresh 128-bit cryptographic salt using the OS CSPRNG.
pub fn generate_random_salt() -> Result<[u8; 16], CryptoError> {
    random_bytes::<16>()
}

/// Derives a 256-bit master KEK from `passphrase` and `salt` using Argon2id v0x13.
pub fn derive_vault_master_kek(
    passphrase: &str,
    salt: &[u8],
    kdf_params: KdfParams,
) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    let params = Params::new(
        kdf_params.m_kib,
        kdf_params.t_cost,
        kdf_params.p_cost,
        Some(32),
    )
    .map_err(|_| CryptoError::UnsafeKdfParams)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);

    let mut master = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(passphrase.as_bytes(), salt, master.as_mut())
        .map_err(|_| CryptoError::KeyDerivation)?;
    Ok(master)
}

/// Derives a domain-separated 256-bit per-scope DEK from `master_kek` using HKDF-SHA256 bound to
/// `(vault_id, namespace, scope)`.
pub fn derive_scope_dek(
    master_kek: &[u8; 32],
    salt: &[u8],
    vault_id: &str,
    namespace: &str,
    scope: &str,
) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
    let mut info_buf = Vec::with_capacity(
        HKDF_INFO_VAULT_DEK_PREFIX.len() + vault_id.len() + namespace.len() + scope.len() + 16,
    );
    push_len_prefixed(&mut info_buf, HKDF_INFO_VAULT_DEK_PREFIX);
    push_len_prefixed(&mut info_buf, vault_id.as_bytes());
    push_len_prefixed(&mut info_buf, namespace.as_bytes());
    push_len_prefixed(&mut info_buf, scope.as_bytes());

    let hkdf_salt = HkdfSalt::new(HKDF_SHA256, salt);
    let prk = hkdf_salt.extract(master_kek);
    let info_slices = [info_buf.as_slice()];
    let okm = prk
        .expand(&info_slices, Aes256KeyType)
        .map_err(|_| CryptoError::KeyDerivation)?;
    let mut dek = Zeroizing::new([0u8; 32]);
    okm.fill(dek.as_mut())
        .map_err(|_| CryptoError::KeyDerivation)?;
    Ok(dek)
}

/// Encrypts `plaintext` into a Vault v2 [`VaultEncryptedEnvelope`] with a fresh Argon2id salt,
/// domain-separated HKDF-SHA256 DEK, fresh 96-bit nonce, and canonical AAD.
pub fn encrypt_vault_envelope(
    plaintext: &[u8],
    passphrase: &str,
    ctx: VaultAadContext,
    cipher: VaultCipher,
    kdf_profile: KdfProfile,
) -> Result<VaultEncryptedEnvelope, CryptoError> {
    encrypt_vault_envelope_with_kdf(plaintext, passphrase, ctx, cipher, kdf_profile.params())
}

/// Encrypts `plaintext` into a Vault v2 [`VaultEncryptedEnvelope`] using explicit [`KdfParams`].
pub fn encrypt_vault_envelope_with_kdf(
    plaintext: &[u8],
    passphrase: &str,
    ctx: VaultAadContext,
    cipher: VaultCipher,
    kdf_params: KdfParams,
) -> Result<VaultEncryptedEnvelope, CryptoError> {
    validate_passphrase(passphrase)?;
    let salt = random_bytes::<16>()?;
    let master_kek = derive_vault_master_kek(passphrase, &salt, kdf_params)?;
    encrypt_vault_envelope_with_kek(plaintext, &master_kek, &salt, kdf_params, ctx, cipher)
}

/// Encrypts `plaintext` for a specific scope using a pre-derived Argon2id `master_kek` and
/// `salt`, deriving an independent HKDF-SHA256 scope DEK and fresh 96-bit random nonce.
pub fn encrypt_vault_envelope_with_kek(
    plaintext: &[u8],
    master_kek: &[u8; 32],
    salt: &[u8; 16],
    kdf_params: KdfParams,
    ctx: VaultAadContext,
    cipher: VaultCipher,
) -> Result<VaultEncryptedEnvelope, CryptoError> {
    let nonce_bytes = random_bytes::<12>()?;
    let compressed = Zeroizing::new(gzip_compress(plaintext)?);

    let mut env = VaultEncryptedEnvelope {
        format: VAULT_ENVELOPE_FORMAT.to_string(),
        envelope_version: VAULT_ENVELOPE_VERSION,
        vault_id: ctx.vault_id,
        namespace: ctx.namespace,
        scope: ctx.scope,
        schema_version: ctx.schema_version,
        revision_id: ctx.revision_id,
        revision: ctx.revision,
        kdf: KDF_ARGON2ID.to_string(),
        kdf_params,
        salt_b64: BASE64.encode(salt),
        cipher,
        nonce_b64: BASE64.encode(nonce_bytes),
        compression: COMPRESSION_GZIP.to_string(),
        device_id: ctx.device_id,
        device_name: ctx.device_name,
        updated_at: ctx.updated_at,
        ciphertext_b64: String::new(),
    };

    let dek = derive_scope_dek(master_kek, salt, &env.vault_id, &env.namespace, &env.scope)?;
    let unbound = UnboundKey::new(cipher.ring_algorithm(), dek.as_ref())
        .map_err(|_| CryptoError::EncryptionFailed)?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad_bytes = env.canonical_aad();

    let mut in_out = Zeroizing::new(compressed.to_vec());
    key.seal_in_place_append_tag(nonce, Aad::from(aad_bytes.as_slice()), &mut *in_out)
        .map_err(|_| CryptoError::EncryptionFailed)?;
    env.ciphertext_b64 = BASE64.encode(in_out.as_slice());
    Ok(env)
}

/// Validates, authenticates AAD, decrypts, and decompresses a [`VaultEncryptedEnvelope`].
pub fn decrypt_vault_envelope(
    envelope: &VaultEncryptedEnvelope,
    passphrase: &str,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    decrypt_vault_envelope_checked(envelope, passphrase, None, None, None, true)
}

/// Decrypts a [`VaultEncryptedEnvelope`] while additionally asserting expected `vault_id`,
/// `namespace`, and/or `scope` before returning any plaintext.
pub fn decrypt_vault_envelope_checked(
    envelope: &VaultEncryptedEnvelope,
    passphrase: &str,
    expected_vault_id: Option<&str>,
    expected_namespace: Option<&str>,
    expected_scope: Option<&str>,
    enforce_production_kdf: bool,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let salt = validate_vault_envelope_header(
        envelope,
        expected_vault_id,
        expected_namespace,
        expected_scope,
        enforce_production_kdf,
    )?;
    let master_kek = derive_vault_master_kek(passphrase, &salt, envelope.kdf_params)?;
    decrypt_vault_envelope_with_kek(
        envelope,
        &master_kek,
        &salt,
        expected_vault_id,
        expected_namespace,
        expected_scope,
        enforce_production_kdf,
    )
}

/// Decrypts a [`VaultEncryptedEnvelope`] using a pre-derived Argon2id `master_kek`.
pub fn decrypt_vault_envelope_with_kek(
    envelope: &VaultEncryptedEnvelope,
    master_kek: &[u8; 32],
    expected_salt: &[u8; 16],
    expected_vault_id: Option<&str>,
    expected_namespace: Option<&str>,
    expected_scope: Option<&str>,
    enforce_production_kdf: bool,
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let salt = validate_vault_envelope_header(
        envelope,
        expected_vault_id,
        expected_namespace,
        expected_scope,
        enforce_production_kdf,
    )?;
    if salt != *expected_salt {
        return Err(CryptoError::AuthenticationFailed(
            "vault scope salt mismatch".to_string(),
        ));
    }

    let nonce_vec = BASE64
        .decode(&envelope.nonce_b64)
        .map_err(|_| CryptoError::InvalidEncoding)?;
    let nonce_bytes: [u8; 12] = nonce_vec
        .try_into()
        .map_err(|_| CryptoError::InvalidEncoding)?;
    let mut ciphertext = Zeroizing::new(
        BASE64
            .decode(&envelope.ciphertext_b64)
            .map_err(|_| CryptoError::InvalidEncoding)?,
    );

    let dek = derive_scope_dek(
        master_kek,
        &salt,
        &envelope.vault_id,
        &envelope.namespace,
        &envelope.scope,
    )?;
    let unbound = UnboundKey::new(envelope.cipher.ring_algorithm(), dek.as_ref())
        .map_err(|_| CryptoError::AuthenticationFailed("invalid cipher key".to_string()))?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad_bytes = envelope.canonical_aad();

    let compressed = key
        .open_in_place(nonce, Aad::from(aad_bytes.as_slice()), &mut ciphertext)
        .map_err(|_| {
            CryptoError::AuthenticationFailed(
                "wrong vault passphrase or tampered ciphertext/AAD".to_string(),
            )
        })?;

    gzip_decompress_bounded(compressed)
}

fn validate_vault_envelope_header(
    envelope: &VaultEncryptedEnvelope,
    expected_vault_id: Option<&str>,
    expected_namespace: Option<&str>,
    expected_scope: Option<&str>,
    enforce_production_kdf: bool,
) -> Result<[u8; 16], CryptoError> {
    if envelope.format != VAULT_ENVELOPE_FORMAT {
        return Err(CryptoError::UnsupportedFormat(envelope.format.clone()));
    }
    if envelope.envelope_version != VAULT_ENVELOPE_VERSION {
        return Err(CryptoError::UnsupportedVersion(envelope.envelope_version));
    }
    if envelope.kdf != KDF_ARGON2ID {
        return Err(CryptoError::UnsupportedKdf(envelope.kdf.clone()));
    }
    if enforce_production_kdf {
        envelope.kdf_params.validate()?;
    } else {
        envelope
            .kdf_params
            .validate_bounds(256, 524_288, 1, 16, 1, 8)?;
    }
    if envelope.compression != COMPRESSION_GZIP {
        return Err(CryptoError::UnsupportedCompression(
            envelope.compression.clone(),
        ));
    }
    if let Some(exp) = expected_vault_id
        && envelope.vault_id != exp
    {
        return Err(CryptoError::AuthenticationFailed(format!(
            "vault_id mismatch (expected '{exp}', got '{}')",
            envelope.vault_id
        )));
    }
    if let Some(exp) = expected_namespace
        && envelope.namespace != exp
    {
        return Err(CryptoError::AuthenticationFailed(format!(
            "namespace mismatch (expected '{exp}', got '{}')",
            envelope.namespace
        )));
    }
    if let Some(exp) = expected_scope
        && envelope.scope != exp
    {
        return Err(CryptoError::AuthenticationFailed(format!(
            "scope mismatch (expected '{exp}', got '{}')",
            envelope.scope
        )));
    }

    let salt_vec = BASE64
        .decode(&envelope.salt_b64)
        .map_err(|_| CryptoError::InvalidEncoding)?;
    let salt: [u8; 16] = salt_vec
        .try_into()
        .map_err(|_| CryptoError::InvalidEncoding)?;
    Ok(salt)
}

// --- Local Encrypted Credentials Vault (`credentials.enc`) ---

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LocalCredentialsEnvelope {
    format: String,
    version: u32,
    kdf: String,
    kdf_params: KdfParams,
    salt_b64: String,
    cipher: String,
    nonce_b64: String,
    ciphertext_b64: String,
}

impl LocalCredentialsEnvelope {
    fn canonical_aad(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(128);
        push_len_prefixed(&mut out, self.format.as_bytes());
        out.extend_from_slice(&self.version.to_be_bytes());
        push_len_prefixed(&mut out, self.kdf.as_bytes());
        out.extend_from_slice(&self.kdf_params.m_kib.to_be_bytes());
        out.extend_from_slice(&self.kdf_params.t_cost.to_be_bytes());
        out.extend_from_slice(&self.kdf_params.p_cost.to_be_bytes());
        push_len_prefixed(&mut out, self.salt_b64.as_bytes());
        push_len_prefixed(&mut out, self.cipher.as_bytes());
        push_len_prefixed(&mut out, self.nonce_b64.as_bytes());
        out
    }
}

/// Encrypts [`ProviderSecrets`] with the domain-separated `local_creds` subkey into serialized
/// authenticated envelope JSON bytes (usable both for `credentials.enc` on disk and in-memory
/// session sealing when disk persistence is disabled).
pub fn seal_encrypted_credentials_bytes(
    secrets: &ProviderSecrets,
    passphrase: &str,
) -> Result<Vec<u8>, CryptoError> {
    seal_encrypted_credentials_bytes_with_kdf(secrets, passphrase, KdfParams::PRODUCTION)
}

pub(crate) fn seal_encrypted_credentials_bytes_with_kdf(
    secrets: &ProviderSecrets,
    passphrase: &str,
    kdf_params: KdfParams,
) -> Result<Vec<u8>, CryptoError> {
    validate_passphrase(passphrase)?;
    let salt = random_bytes::<16>()?;
    let nonce_bytes = random_bytes::<12>()?;
    let mut env = LocalCredentialsEnvelope {
        format: LOCAL_CREDS_FORMAT.to_string(),
        version: LOCAL_CREDS_VERSION,
        kdf: KDF_ARGON2ID.to_string(),
        kdf_params,
        salt_b64: BASE64.encode(salt),
        cipher: CIPHER_AES_256_GCM.to_string(),
        nonce_b64: BASE64.encode(nonce_bytes),
        ciphertext_b64: String::new(),
    };

    let subkey = derive_subkey(passphrase, &salt, kdf_params, HKDF_INFO_LOCAL_CREDS)?;
    let unbound = UnboundKey::new(&AES_256_GCM, subkey.as_ref())
        .map_err(|_| CryptoError::EncryptionFailed)?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad_bytes = env.canonical_aad();

    let mut plain_buf =
        Zeroizing::new(serde_json::to_vec(secrets).map_err(|_| CryptoError::EncryptionFailed)?);
    key.seal_in_place_append_tag(nonce, Aad::from(aad_bytes.as_slice()), &mut *plain_buf)
        .map_err(|_| CryptoError::EncryptionFailed)?;
    env.ciphertext_b64 = BASE64.encode(plain_buf.as_slice());

    serde_json::to_vec_pretty(&env).map_err(|_| CryptoError::EncryptionFailed)
}

/// Decrypts [`ProviderSecrets`] from serialized local-credentials envelope JSON bytes using the
/// domain-separated `local_creds` key.
pub fn open_encrypted_credentials_bytes(
    raw: &[u8],
    passphrase: &str,
) -> Result<ProviderSecrets, CryptoError> {
    open_encrypted_credentials_bytes_inner(raw, passphrase, true)
}

pub(crate) fn open_encrypted_credentials_bytes_inner(
    raw: &[u8],
    passphrase: &str,
    enforce_production_kdf: bool,
) -> Result<ProviderSecrets, CryptoError> {
    let env: LocalCredentialsEnvelope =
        serde_json::from_slice(raw).map_err(|_| CryptoError::DecryptionFailed)?;
    if env.format != LOCAL_CREDS_FORMAT {
        return Err(CryptoError::UnsupportedFormat(env.format));
    }
    if env.version != LOCAL_CREDS_VERSION {
        return Err(CryptoError::UnsupportedVersion(env.version));
    }
    if env.kdf != KDF_ARGON2ID {
        return Err(CryptoError::UnsupportedKdf(env.kdf));
    }
    if enforce_production_kdf {
        env.kdf_params.validate()?;
    } else {
        env.kdf_params.validate_bounds(256, 524_288, 1, 16, 1, 8)?;
    }
    if env.cipher != CIPHER_AES_256_GCM {
        return Err(CryptoError::UnsupportedCipher(env.cipher));
    }

    let salt = BASE64
        .decode(&env.salt_b64)
        .map_err(|_| CryptoError::InvalidEncoding)?;
    if salt.len() != 16 {
        return Err(CryptoError::InvalidEncoding);
    }
    let nonce_vec = BASE64
        .decode(&env.nonce_b64)
        .map_err(|_| CryptoError::InvalidEncoding)?;
    let nonce_bytes: [u8; 12] = nonce_vec
        .try_into()
        .map_err(|_| CryptoError::InvalidEncoding)?;
    let mut ciphertext = BASE64
        .decode(&env.ciphertext_b64)
        .map_err(|_| CryptoError::InvalidEncoding)?;

    let subkey = derive_subkey(passphrase, &salt, env.kdf_params, HKDF_INFO_LOCAL_CREDS)?;
    let unbound = UnboundKey::new(&AES_256_GCM, subkey.as_ref())
        .map_err(|_| CryptoError::DecryptionFailed)?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);
    let aad_bytes = env.canonical_aad();

    let plain_slice = key
        .open_in_place(nonce, Aad::from(aad_bytes.as_slice()), &mut ciphertext)
        .map_err(|_| CryptoError::DecryptionFailed)?;
    let secrets: ProviderSecrets =
        serde_json::from_slice(plain_slice).map_err(|_| CryptoError::DecryptionFailed)?;
    Ok(secrets)
}

/// Encrypts [`ProviderSecrets`] with the domain-separated `local_creds` subkey and writes
/// atomically to `path` (mode `0600` on Unix).
pub fn save_encrypted_credentials(
    path: &Path,
    secrets: &ProviderSecrets,
    passphrase: &str,
) -> Result<(), CryptoError> {
    save_encrypted_credentials_with_kdf(path, secrets, passphrase, KdfParams::PRODUCTION)
}

pub(crate) fn save_encrypted_credentials_with_kdf(
    path: &Path,
    secrets: &ProviderSecrets,
    passphrase: &str,
    kdf_params: KdfParams,
) -> Result<(), CryptoError> {
    let serialized = seal_encrypted_credentials_bytes_with_kdf(secrets, passphrase, kdf_params)?;
    write_private_file_atomic(path, &serialized)
}

/// Loads and decrypts [`ProviderSecrets`] from `path` using the domain-separated `local_creds` key.
pub fn load_encrypted_credentials(
    path: &Path,
    passphrase: &str,
) -> Result<ProviderSecrets, CryptoError> {
    load_encrypted_credentials_inner(path, passphrase, true)
}

pub(crate) fn load_encrypted_credentials_inner(
    path: &Path,
    passphrase: &str,
    enforce_production_kdf: bool,
) -> Result<ProviderSecrets, CryptoError> {
    let raw = std::fs::read(path).map_err(|e| CryptoError::Io(e.to_string()))?;
    open_encrypted_credentials_bytes_inner(&raw, passphrase, enforce_production_kdf)
}

/// Writes `bytes` atomically via a unique sibling temp file, restricting permissions to `0600` on Unix.
pub fn write_private_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), CryptoError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| CryptoError::Io(e.to_string()))?;

    let tmp_name = format!(
        ".{}.tmp.{}",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("vault"),
        uuid::Uuid::new_v4()
    );
    let tmp_path = parent.join(tmp_name);

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CryptoError::Io(err.to_string()));
    }

    #[cfg(windows)]
    let rename_res = match std::fs::rename(&tmp_path, target) {
        Ok(()) => Ok(()),
        Err(_) if target.exists() => {
            std::fs::remove_file(target).and_then(|()| std::fs::rename(&tmp_path, target))
        }
        Err(err) => Err(err),
    };
    #[cfg(not(windows))]
    let rename_res = std::fs::rename(&tmp_path, target);

    if let Err(err) = rename_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CryptoError::Io(err.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta() -> EnvelopeMetadata {
        EnvelopeMetadata {
            device_id: "dev-001".to_string(),
            device_name: "workstation".to_string(),
            updated_at: "2026-12-21T01:00:00Z".to_string(),
            revision: 3,
            scopes: vec!["core_terminal".to_string(), "appearance".to_string()],
        }
    }

    #[test]
    fn envelope_roundtrip_wrong_passphrase_and_tamper_detection() {
        let plaintext = br#"{"schema_version":1,"terminal":{"font_size":14.0}}"#;
        let pass = "correct-horse-battery-staple";

        let env = encrypt_envelope_with_kdf(plaintext, pass, sample_meta(), KdfParams::TEST_FAST)
            .expect("encrypt envelope");

        // Fresh random salt & nonce guarantee ciphertext differs on every push.
        let env2 = encrypt_envelope_with_kdf(plaintext, pass, sample_meta(), KdfParams::TEST_FAST)
            .expect("encrypt envelope 2");
        assert_ne!(env.salt_b64, env2.salt_b64);
        assert_ne!(env.nonce_b64, env2.nonce_b64);
        assert_ne!(env.ciphertext_b64, env2.ciphertext_b64);
        assert_ne!(env.envelope_hash(), env2.envelope_hash());

        // Valid decryption recovers exact plaintext.
        let decrypted =
            decrypt_envelope_inner(&env, pass, false).expect("decrypt with right passphrase");
        assert_eq!(decrypted.as_slice(), plaintext);

        // Production decoder MUST reject weak TEST_FAST KDF parameters (KDF downgrade protection).
        assert!(matches!(
            decrypt_envelope(&env, pass),
            Err(CryptoError::UnsafeKdfParams)
        ));

        // Wrong passphrase fails authentication.
        assert!(matches!(
            decrypt_envelope_inner(&env, "wrong-passphrase-123", false),
            Err(CryptoError::DecryptionFailed)
        ));

        // Tampering ANY authenticated header field (e.g. revision or scopes) MUST fail AAD verification.
        let mut tampered_rev = env.clone();
        tampered_rev.revision = 999;
        assert!(matches!(
            decrypt_envelope_inner(&tampered_rev, pass, false),
            Err(CryptoError::DecryptionFailed)
        ));

        let mut tampered_scopes = env.clone();
        tampered_scopes.scopes.push("plugins".to_string());
        assert!(matches!(
            decrypt_envelope_inner(&tampered_scopes, pass, false),
            Err(CryptoError::DecryptionFailed)
        ));

        // Tampering ciphertext fails GCM tag verification.
        let mut ct = BASE64.decode(&env.ciphertext_b64).unwrap();
        ct[0] ^= 0xFF;
        let mut tampered_ct = env;
        tampered_ct.ciphertext_b64 = BASE64.encode(&ct);
        assert!(matches!(
            decrypt_envelope_inner(&tampered_ct, pass, false),
            Err(CryptoError::DecryptionFailed)
        ));
    }

    #[test]
    fn weak_passphrase_and_decompression_bomb_are_rejected() {
        assert!(matches!(
            encrypt_envelope_with_kdf(b"hi", "short", sample_meta(), KdfParams::TEST_FAST),
            Err(CryptoError::WeakPassphrase)
        ));

        // Highly compressible 17 MiB of zeros compresses to ~17 KiB -> must trip 16 MiB cap.
        let huge = vec![0u8; MAX_DECOMPRESSED_BYTES + 1024 * 1024];
        let env = encrypt_envelope_with_kdf(
            &huge,
            "super-strong-passphrase",
            sample_meta(),
            KdfParams::TEST_FAST,
        )
        .expect("encrypt compressible payload");
        assert!(matches!(
            decrypt_envelope_inner(&env, "super-strong-passphrase", false),
            Err(CryptoError::DecompressionLimitExceeded)
        ));
    }

    #[test]
    fn local_credentials_vault_encrypts_and_isolates_domain_key() {
        let dir = std::env::temp_dir().join(format!("pawsh-sync-creds-{}", uuid::Uuid::new_v4()));
        let path = dir.join("credentials.enc");
        let secrets = ProviderSecrets {
            github_pat: "ghp_test_token_abcdef".to_string(),
            webdav_password: "dav_secret_password".to_string(),
            s3_secret_access_key: "s3_secret_key_xyz".to_string(),
            team_passphrases: std::collections::BTreeMap::new(),
        };

        save_encrypted_credentials_with_kdf(
            &path,
            &secrets,
            "master-passphrase-123",
            KdfParams::TEST_FAST,
        )
        .expect("save encrypted creds");

        // File on disk MUST NOT contain any plaintext secret strings.
        let raw_on_disk = std::fs::read_to_string(&path).expect("read vault file");
        assert!(!raw_on_disk.contains("ghp_test_token_abcdef"));
        assert!(!raw_on_disk.contains("dav_secret_password"));
        assert!(!raw_on_disk.contains("s3_secret_key_xyz"));

        // Decrypt with right passphrase succeeds; wrong passphrase fails.
        let loaded = load_encrypted_credentials_inner(&path, "master-passphrase-123", false)
            .expect("load encrypted creds");
        assert_eq!(loaded, secrets);
        assert!(matches!(
            load_encrypted_credentials_inner(&path, "wrong-passphrase-999", false),
            Err(CryptoError::DecryptionFailed)
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vault_v2_aead_roundtrip_ciphers_nonce_uniqueness_and_aad_binding() {
        let plaintext =
            br#"{"credentials":[{"id":"password:root@prod:22","secret":"top-secret-99"}]}"#;
        let pass = "vault-master-passphrase-2026";

        for cipher in VaultCipher::ALL {
            let ctx = VaultAadContext {
                vault_id: "team-sre".to_string(),
                namespace: "team/team-sre".to_string(),
                scope: "ssh_credentials".to_string(),
                schema_version: 1,
                revision_id: "rev-uuid-001".to_string(),
                revision: 4,
                device_id: "dev-1".to_string(),
                device_name: "workstation".to_string(),
                updated_at: "2026-12-21T09:00:00Z".to_string(),
            };

            let env1 = encrypt_vault_envelope_with_kdf(
                plaintext,
                pass,
                ctx.clone(),
                cipher,
                KdfParams::TEST_FAST,
            )
            .expect("encrypt vault env 1");
            let env2 =
                encrypt_vault_envelope_with_kdf(plaintext, pass, ctx, cipher, KdfParams::TEST_FAST)
                    .expect("encrypt vault env 2");

            // Nonce & salt uniqueness guarantees semantic security on identical plaintext.
            assert_ne!(env1.salt_b64, env2.salt_b64);
            assert_ne!(env1.nonce_b64, env2.nonce_b64);
            assert_ne!(env1.ciphertext_b64, env2.ciphertext_b64);

            // Serialized envelope contains zero plaintext secret leakage.
            let serialized = serde_json::to_string(&env1).unwrap();
            assert!(!serialized.contains("top-secret-99"));
            assert!(!serialized.contains("password:root@prod:22"));

            // Valid decrypt recovers exact plaintext.
            let dec = decrypt_vault_envelope_checked(
                &env1,
                pass,
                Some("team-sre"),
                Some("team/team-sre"),
                Some("ssh_credentials"),
                false,
            )
            .expect("decrypt valid vault envelope");
            assert_eq!(dec.as_slice(), plaintext);

            // Wrong passphrase fails cleanly with structured AuthenticationFailed.
            assert!(matches!(
                decrypt_vault_envelope_checked(
                    &env1,
                    "wrong-vault-passphrase",
                    None,
                    None,
                    None,
                    false
                ),
                Err(CryptoError::AuthenticationFailed(_))
            ));

            // Production decoder rejects TEST_FAST KDF downgrade.
            assert!(matches!(
                decrypt_vault_envelope(&env1, pass),
                Err(CryptoError::UnsafeKdfParams)
            ));

            // Tampering ANY AAD-bound field (vault_id, namespace, scope, schema_version, revision_id) MUST fail!
            let mut t_vault = env1.clone();
            t_vault.vault_id = "other-vault".to_string();
            assert!(matches!(
                decrypt_vault_envelope_checked(&t_vault, pass, None, None, None, false),
                Err(CryptoError::AuthenticationFailed(_))
            ));

            let mut t_ns = env1.clone();
            t_ns.namespace = "personal".to_string();
            assert!(matches!(
                decrypt_vault_envelope_checked(&t_ns, pass, None, None, None, false),
                Err(CryptoError::AuthenticationFailed(_))
            ));

            let mut t_scope = env1.clone();
            t_scope.scope = "snippets".to_string();
            assert!(matches!(
                decrypt_vault_envelope_checked(&t_scope, pass, None, None, None, false),
                Err(CryptoError::AuthenticationFailed(_))
            ));

            let mut t_schema = env1.clone();
            t_schema.schema_version = 99;
            assert!(matches!(
                decrypt_vault_envelope_checked(&t_schema, pass, None, None, None, false),
                Err(CryptoError::AuthenticationFailed(_))
            ));

            let mut t_rev = env1.clone();
            t_rev.revision_id = "rev-uuid-tampered".to_string();
            assert!(matches!(
                decrypt_vault_envelope_checked(&t_rev, pass, None, None, None, false),
                Err(CryptoError::AuthenticationFailed(_))
            ));

            // Tampering ciphertext fails AEAD tag verification.
            let mut ct = BASE64.decode(&env1.ciphertext_b64).unwrap();
            ct[0] ^= 0xAA;
            let mut t_ct = env1;
            t_ct.ciphertext_b64 = BASE64.encode(&ct);
            assert!(matches!(
                decrypt_vault_envelope_checked(&t_ct, pass, None, None, None, false),
                Err(CryptoError::AuthenticationFailed(_))
            ));
        }
    }

    #[test]
    fn hkdf_domain_separation_derives_distinct_keys_per_scope_and_namespace() {
        let salt = [7u8; 16];
        let kek = derive_vault_master_kek("same-passphrase-123", &salt, KdfParams::TEST_FAST)
            .expect("kek");
        let k_cred = derive_scope_dek(&kek, &salt, "personal", "personal", "ssh_credentials")
            .expect("cred dek");
        let k_snip =
            derive_scope_dek(&kek, &salt, "personal", "personal", "snippets").expect("snip dek");
        let k_team = derive_scope_dek(&kek, &salt, "team-a", "team/team-a", "ssh_credentials")
            .expect("team dek");

        assert_ne!(k_cred.as_ref(), k_snip.as_ref());
        assert_ne!(k_cred.as_ref(), k_team.as_ref());
        assert_ne!(k_snip.as_ref(), k_team.as_ref());
    }
}
