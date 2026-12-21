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
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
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
pub const LOCAL_CREDS_FORMAT: &str = "pawsh-cloud-sync-local-creds";
pub const LOCAL_CREDS_VERSION: u32 = 1;
pub const KDF_ARGON2ID: &str = "argon2id";
pub const CIPHER_AES_256_GCM: &str = "aes-256-gcm";
pub const COMPRESSION_GZIP: &str = "gzip";

const HKDF_INFO_REMOTE_VAULT: &[u8] = b"pawsh.cloud_sync.remote_vault.v1";
const HKDF_INFO_LOCAL_CREDS: &[u8] = b"pawsh.cloud_sync.local_creds.v1";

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
    /// OWASP-aligned Argon2id production profile (64 MiB, 3 passes, 1 lane).
    pub const PRODUCTION: Self = Self {
        m_kib: 65_536,
        t_cost: 3,
        p_cost: 1,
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
        out.extend_from_slice(&(self.scopes.len() as u32).to_be_bytes());
        for scope in &self.scopes {
            push_len_prefixed(&mut out, scope.as_bytes());
        }
        out
    }
}

#[inline]
fn push_len_prefixed(buf: &mut Vec<u8>, bytes: &[u8]) {
    buf.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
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

    let serialized = serde_json::to_vec_pretty(&env).map_err(|_| CryptoError::EncryptionFailed)?;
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
    let env: LocalCredentialsEnvelope =
        serde_json::from_slice(&raw).map_err(|_| CryptoError::DecryptionFailed)?;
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

    let rename_res = match std::fs::rename(&tmp_path, target) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) if target.exists() => {
            std::fs::remove_file(target).and_then(|()| std::fs::rename(&tmp_path, target))
        }
        Err(err) => Err(err),
    };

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
}
