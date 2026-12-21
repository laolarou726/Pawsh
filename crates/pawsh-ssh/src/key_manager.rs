//! Pure-Rust built-in SSH Key Manager:
//! - Key pair generation (Ed25519, ECDSA NIST P-256 / P-384, RSA 2048 / 4096) via `ssh-key` + OS CSPRNG
//! - Optional OpenSSH passphrase encryption (`PrivateKey::encrypt`)
//! - Public & private key inspection with SHA-256 and RFC 1321 MD5 fingerprints
//! - Idempotent one-click `ssh-copy-id` over an active SSH/SFTP session enforcing `0700` / `0600` permissions.

use crate::session::LiveSshSession;
use crate::sftp::protocol::FileAttributes;
use crate::sftp::{SftpClient, SftpError, join_remote_path};
use russh::keys::key::safe_rng;
use serde::{Deserialize, Serialize};
use ssh_key::private::{EcdsaKeypair, Ed25519Keypair, KeypairData, RsaKeypair};
use ssh_key::public::KeyData;
use ssh_key::{EcdsaCurve, HashAlg, LineEnding, PrivateKey, PublicKey};
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;
use zeroize::Zeroizing;

/// Maximum `authorized_keys` size read during `ssh-copy-id` (2 MiB).
const MAX_AUTHORIZED_KEYS_BYTES: usize = 2 * 1024 * 1024;

static COPY_ID_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Errors returned by [`SshKeyManager`] operations.
#[derive(Debug, Error)]
pub enum KeyManagerError {
    #[error("SSH key cryptographic error: {0}")]
    Crypto(String),
    #[error("invalid SSH key format: {0}")]
    InvalidKey(String),
    #[error("refusing to overwrite existing key file at {0}")]
    AlreadyExists(PathBuf),
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("SFTP error during ssh-copy-id: {0}")]
    Sftp(#[from] SftpError),
}

/// Supported pure-Rust SSH key generation algorithms and key sizes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyAlgorithmSpec {
    #[default]
    Ed25519,
    EcdsaP256,
    EcdsaP384,
    Rsa2048,
    Rsa4096,
}

impl KeyAlgorithmSpec {
    /// Returns the conventional default filename under `~/.ssh/` for this algorithm.
    pub const fn default_filename(self) -> &'static str {
        match self {
            Self::Ed25519 => "id_ed25519",
            Self::EcdsaP256 | Self::EcdsaP384 => "id_ecdsa",
            Self::Rsa2048 | Self::Rsa4096 => "id_rsa",
        }
    }

    /// Returns the bit length of the generated key.
    pub const fn bits(self) -> u32 {
        match self {
            Self::Ed25519 | Self::EcdsaP256 => 256,
            Self::EcdsaP384 => 384,
            Self::Rsa2048 => 2048,
            Self::Rsa4096 => 4096,
        }
    }
}

/// Metadata & fingerprints extracted from an SSH public key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicKeyInfo {
    pub algorithm: String,
    pub key_bits: Option<u32>,
    pub comment: String,
    /// OpenSSH SHA-256 fingerprint (`SHA256:...`).
    pub fingerprint_sha256: String,
    /// Legacy OpenSSH MD5 fingerprint (`MD5:xx:xx:...`).
    pub fingerprint_md5: String,
    pub openssh_public_key: String,
}

/// Metadata extracted from a local private key file on disk (including encrypted OpenSSH keys).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivateKeyFileInfo {
    pub path: PathBuf,
    pub public_key_path: Option<PathBuf>,
    pub certificate_path: Option<PathBuf>,
    pub is_encrypted: bool,
    pub public_key: PublicKeyInfo,
}

/// Generated SSH key pair in OpenSSH wire/PEM formats with zeroized private key buffer.
#[derive(Clone)]
pub struct GeneratedKeyPair {
    pub algorithm: KeyAlgorithmSpec,
    pub private_key_openssh: Zeroizing<String>,
    pub public_key_openssh: String,
    pub info: PublicKeyInfo,
    pub encrypted: bool,
}

impl std::fmt::Debug for GeneratedKeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeneratedKeyPair")
            .field("algorithm", &self.algorithm)
            .field("private_key_openssh", &"[REDACTED]")
            .field("public_key_openssh", &self.public_key_openssh)
            .field("info", &self.info)
            .field("encrypted", &self.encrypted)
            .finish()
    }
}

/// Result of an idempotent [`SshKeyManager::copy_id`] or [`SshKeyManager::copy_id_via_sftp`] call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyIdOutcome {
    /// Public key was appended to remote `~/.ssh/authorized_keys`.
    Added,
    /// Public key was already present in remote `~/.ssh/authorized_keys` (no duplicate written).
    AlreadyPresent,
}

/// Pure-Rust SSH key generation, inspection, fingerprinting, and `ssh-copy-id` manager.
pub struct SshKeyManager;

impl SshKeyManager {
    /// Generates a fresh SSH key pair purely in Rust using the OS CSPRNG, optionally encrypting
    /// the OpenSSH private key with `passphrase`.
    pub fn generate(
        spec: KeyAlgorithmSpec,
        comment: &str,
        passphrase: Option<&str>,
    ) -> Result<GeneratedKeyPair, KeyManagerError> {
        let mut rng = safe_rng();
        let keypair_data = match spec {
            KeyAlgorithmSpec::Ed25519 => KeypairData::Ed25519(Ed25519Keypair::random(&mut rng)),
            KeyAlgorithmSpec::EcdsaP256 => KeypairData::Ecdsa(
                EcdsaKeypair::random(&mut rng, EcdsaCurve::NistP256)
                    .map_err(|e| KeyManagerError::Crypto(e.to_string()))?,
            ),
            KeyAlgorithmSpec::EcdsaP384 => KeypairData::Ecdsa(
                EcdsaKeypair::random(&mut rng, EcdsaCurve::NistP384)
                    .map_err(|e| KeyManagerError::Crypto(e.to_string()))?,
            ),
            KeyAlgorithmSpec::Rsa2048 => KeypairData::Rsa(
                RsaKeypair::random(&mut rng, 2048)
                    .map_err(|e| KeyManagerError::Crypto(e.to_string()))?,
            ),
            KeyAlgorithmSpec::Rsa4096 => KeypairData::Rsa(
                RsaKeypair::random(&mut rng, 4096)
                    .map_err(|e| KeyManagerError::Crypto(e.to_string()))?,
            ),
        };

        let mut private_key = PrivateKey::new(keypair_data, comment.trim())
            .map_err(|e| KeyManagerError::Crypto(e.to_string()))?;
        // Capture public key with its comment before encryption (OpenSSH encrypts the private
        // block containing the comment, leaving `encrypted_key.public_key().comment()` empty).
        let public_key = private_key.public_key().clone();

        let encrypted = if let Some(pw) = passphrase.filter(|p| !p.is_empty()) {
            private_key = private_key
                .encrypt(&mut rng, pw)
                .map_err(|e| KeyManagerError::Crypto(format!("failed to encrypt key: {e}")))?;
            true
        } else {
            false
        };

        let private_pem = private_key
            .to_openssh(LineEnding::LF)
            .map_err(|e| KeyManagerError::Crypto(e.to_string()))?;
        let info = Self::inspect_public_key(&public_key)?;
        let public_key_openssh = info.openssh_public_key.clone();

        Ok(GeneratedKeyPair {
            algorithm: spec,
            private_key_openssh: Zeroizing::new(private_pem.to_string()),
            public_key_openssh,
            info,
            encrypted,
        })
    }

    /// Generates a key pair and writes `<private_key_path>` (mode `0o600` on Unix) and
    /// `<private_key_path>.pub` (mode `0o644` on Unix), creating parent directories with `0o700`.
    pub fn generate_and_save(
        spec: KeyAlgorithmSpec,
        private_key_path: &Path,
        comment: &str,
        passphrase: Option<&str>,
        overwrite: bool,
    ) -> Result<GeneratedKeyPair, KeyManagerError> {
        let pub_path = public_key_path_for(private_key_path);
        if !overwrite && (private_key_path.exists() || pub_path.exists()) {
            let existing = if private_key_path.exists() {
                private_key_path.to_path_buf()
            } else {
                pub_path
            };
            return Err(KeyManagerError::AlreadyExists(existing));
        }

        let generated = Self::generate(spec, comment, passphrase)?;

        if let Some(parent) = private_key_path.parent()
            && !parent.as_os_str().is_empty()
            && !parent.exists()
        {
            std::fs::create_dir_all(parent).map_err(|source| KeyManagerError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700)).map_err(
                    |source| KeyManagerError::Io {
                        path: parent.to_path_buf(),
                        source,
                    },
                )?;
            }
        }

        write_key_file(
            private_key_path,
            generated.private_key_openssh.as_bytes(),
            0o600,
            overwrite,
        )?;

        let mut pub_line = generated.public_key_openssh.clone();
        if !pub_line.ends_with('\n') {
            pub_line.push('\n');
        }
        write_key_file(&pub_path, pub_line.as_bytes(), 0o644, overwrite)?;

        Ok(generated)
    }

    /// Inspects an [`ssh_key::PublicKey`], returning key type, bit length, comment, and both
    /// SHA-256 and MD5 fingerprints.
    pub fn inspect_public_key(key: &PublicKey) -> Result<PublicKeyInfo, KeyManagerError> {
        let algorithm = key.algorithm().as_str().to_string();
        let key_bits = public_key_bits(key.key_data());
        let comment = key.comment().to_string();
        let fingerprint_sha256 = key.fingerprint(HashAlg::Sha256).to_string();
        let fingerprint_md5 = fingerprint_md5(key)?;
        let openssh_public_key = key
            .to_openssh()
            .map_err(|e| KeyManagerError::InvalidKey(e.to_string()))?;

        Ok(PublicKeyInfo {
            algorithm,
            key_bits,
            comment,
            fingerprint_sha256,
            fingerprint_md5,
            openssh_public_key,
        })
    }

    /// Parses and inspects an OpenSSH public key string (`"ssh-ed25519 AAAA... comment"`).
    pub fn inspect_public_key_str(openssh_pub: &str) -> Result<PublicKeyInfo, KeyManagerError> {
        let key = PublicKey::from_openssh(openssh_pub.trim())
            .map_err(|e| KeyManagerError::InvalidKey(e.to_string()))?;
        Self::inspect_public_key(&key)
    }

    /// Reads and inspects a `.pub` public key file from disk.
    pub fn inspect_public_key_file(path: &Path) -> Result<PublicKeyInfo, KeyManagerError> {
        let content = std::fs::read_to_string(path).map_err(|source| KeyManagerError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::inspect_public_key_str(&content)
    }

    /// Inspects an OpenSSH private key file on disk without requiring its passphrase (OpenSSH
    /// private key headers expose the public key even when the private scalar is encrypted).
    pub fn inspect_private_key_file(path: &Path) -> Result<PrivateKeyFileInfo, KeyManagerError> {
        let content = std::fs::read_to_string(path).map_err(|source| KeyManagerError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let key = PrivateKey::from_openssh(&content)
            .map_err(|e| KeyManagerError::InvalidKey(e.to_string()))?;
        let is_encrypted = key.is_encrypted();
        let mut public_key = Self::inspect_public_key(key.public_key())?;

        let pub_candidate = public_key_path_for(path);
        let public_key_path = pub_candidate.is_file().then_some(pub_candidate);

        // Encrypted OpenSSH private keys hide the comment inside the ciphertext; enrich from
        // the companion `.pub` file when its public key material matches.
        if public_key.comment.is_empty()
            && let Some(ref pub_path) = public_key_path
            && let Ok(pub_info) = Self::inspect_public_key_file(pub_path)
            && pub_info.fingerprint_sha256 == public_key.fingerprint_sha256
            && !pub_info.comment.is_empty()
        {
            public_key.comment = pub_info.comment;
            public_key.openssh_public_key = pub_info.openssh_public_key;
        }

        let cert_candidate = certificate_path_for(path);
        let certificate_path = cert_candidate.is_file().then_some(cert_candidate);

        Ok(PrivateKeyFileInfo {
            path: path.to_path_buf(),
            public_key_path,
            certificate_path,
            is_encrypted,
            public_key,
        })
    }

    /// Scans `ssh_dir` (e.g. `~/.ssh`) and returns metadata for every valid OpenSSH private key file.
    pub fn list_ssh_dir_keys(ssh_dir: &Path) -> Vec<PrivateKeyFileInfo> {
        let Ok(read_dir) = std::fs::read_dir(ssh_dir) else {
            return Vec::new();
        };
        let mut keys = Vec::new();
        for entry in read_dir.filter_map(Result::ok) {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if Path::new(name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pub"))
                || name == "config"
                || name == "known_hosts"
                || name == "authorized_keys"
                || name.starts_with("known_hosts.")
            {
                continue;
            }
            if let Ok(info) = Self::inspect_private_key_file(&path) {
                keys.push(info);
            }
        }
        keys.sort_by(|a, b| a.path.cmp(&b.path));
        keys
    }

    /// Installs `public_key` idempotently into remote `~/.ssh/authorized_keys` over an active
    /// [`LiveSshSession`], enforcing `0700` on `~/.ssh` and `0600` on `authorized_keys`.
    pub async fn copy_id(
        session: &LiveSshSession,
        public_key: &PublicKey,
    ) -> Result<CopyIdOutcome, KeyManagerError> {
        let sftp = SftpClient::from_live_session(session.clone()).await?;
        let res = Self::copy_id_via_sftp(&sftp, public_key).await;
        let _ = sftp.close().await;
        res
    }

    /// Installs `public_key` idempotently into remote `~/.ssh/authorized_keys` over an open
    /// [`SftpClient`], enforcing `0700` on `~/.ssh` and `0600` on `authorized_keys`.
    pub async fn copy_id_via_sftp(
        sftp: &SftpClient,
        public_key: &PublicKey,
    ) -> Result<CopyIdOutcome, KeyManagerError> {
        let home = sftp.realpath(".").await?;
        let ssh_dir = join_remote_path(&home, ".ssh");
        let auth_keys_path = join_remote_path(&ssh_dir, "authorized_keys");

        match sftp.stat(&ssh_dir).await {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(KeyManagerError::Sftp(SftpError::Protocol(format!(
                    "remote '{ssh_dir}' exists and is not a directory"
                ))));
            }
            Err(err) if err.is_not_found() => {
                sftp.mkdir(&ssh_dir, Some(0o700)).await?;
            }
            Err(err) => return Err(KeyManagerError::Sftp(err)),
        }
        sftp.set_permissions(&ssh_dir, 0o700).await?;

        let existing = match sftp
            .read_file_bytes(&auth_keys_path, MAX_AUTHORIZED_KEYS_BYTES)
            .await
        {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(err) if err.is_not_found() => String::new(),
            Err(err) => return Err(KeyManagerError::Sftp(err)),
        };

        let (updated, outcome) = append_authorized_key_idempotent(&existing, public_key)?;
        if outcome == CopyIdOutcome::AlreadyPresent {
            // Still ensure strict 0600 permissions on existing authorized_keys.
            let _ = sftp.set_permissions(&auth_keys_path, 0o600).await;
            return Ok(CopyIdOutcome::AlreadyPresent);
        }

        // Write via sibling temp file + atomic rename when supported, falling back to direct write.
        let seq = COPY_ID_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = join_remote_path(
            &ssh_dir,
            &format!(".authorized_keys.pawsh-{}-{seq}.tmp", std::process::id()),
        );
        let attrs = FileAttributes::with_permissions(0o600);
        let atomic_ok = if sftp
            .write_file_bytes_with_attrs(&tmp_path, updated.as_bytes(), attrs)
            .await
            .is_ok()
        {
            if sftp.rename(&tmp_path, &auth_keys_path).await.is_ok() {
                true
            } else {
                let _ = sftp.remove_file(&tmp_path).await;
                false
            }
        } else {
            let _ = sftp.remove_file(&tmp_path).await;
            false
        };

        if !atomic_ok {
            sftp.write_file_bytes(&auth_keys_path, updated.as_bytes())
                .await?;
        }
        sftp.set_permissions(&auth_keys_path, 0o600).await?;
        Ok(CopyIdOutcome::Added)
    }
}

/// Computes the standard OpenSSH MD5 fingerprint (`MD5:xx:xx:...:xx`) for a public key purely in Rust.
pub fn fingerprint_md5(key: &PublicKey) -> Result<String, KeyManagerError> {
    let blob = key
        .to_bytes()
        .map_err(|e| KeyManagerError::InvalidKey(e.to_string()))?;
    let digest = md5(&blob);
    let mut out = String::with_capacity(4 + 16 * 3);
    out.push_str("MD5:");
    for (idx, byte) in digest.iter().enumerate() {
        if idx > 0 {
            out.push(':');
        }
        let _ = write!(out, "{byte:02x}");
    }
    Ok(out)
}

/// Appends `public_key` to an `authorized_keys` file string only if the key material is not already
/// present (ignoring comment differences).
pub fn append_authorized_key_idempotent(
    existing: &str,
    public_key: &PublicKey,
) -> Result<(String, CopyIdOutcome), KeyManagerError> {
    let single_line = sanitize_authorized_key_line(public_key)?;
    if authorized_keys_contains_key(existing, public_key) {
        return Ok((existing.to_string(), CopyIdOutcome::AlreadyPresent));
    }

    let mut out = existing.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&single_line);
    out.push('\n');
    Ok((out, CopyIdOutcome::Added))
}

/// Returns `true` if `authorized_keys_content` already contains an entry matching `target`'s key material.
pub fn authorized_keys_contains_key(authorized_keys_content: &str, target: &PublicKey) -> bool {
    let target_data = target.key_data();
    for raw_line in authorized_keys_content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Ok(parsed) = PublicKey::from_openssh(trimmed)
            && parsed.key_data() == target_data
        {
            return true;
        }
        // Also handle lines prefixed with authorized_keys options (e.g. `no-pty,from="..." ssh-ed25519 AAAA...`).
        if let Some(after_opts) = strip_authorized_keys_options(trimmed)
            && let Ok(parsed) = PublicKey::from_openssh(after_opts)
            && parsed.key_data() == target_data
        {
            return true;
        }
    }
    false
}

fn strip_authorized_keys_options(line: &str) -> Option<&str> {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            c if c.is_ascii_whitespace() && !in_quotes => {
                let rest = line[idx..].trim_start();
                if !rest.is_empty() {
                    return Some(rest);
                }
            }
            _ => {}
        }
    }
    None
}

fn sanitize_authorized_key_line(public_key: &PublicKey) -> Result<String, KeyManagerError> {
    let raw = public_key
        .to_openssh()
        .map_err(|e| KeyManagerError::InvalidKey(e.to_string()))?;
    let cleaned = raw.replace(['\r', '\n'], " ");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return Err(KeyManagerError::InvalidKey(
            "public key encoded to empty string".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Returns the companion `.pub` path for a private key path (`~/.ssh/id_ed25519` -> `~/.ssh/id_ed25519.pub`).
pub fn public_key_path_for(private_key_path: &Path) -> PathBuf {
    let mut os = private_key_path.as_os_str().to_os_string();
    os.push(".pub");
    PathBuf::from(os)
}

/// Returns OpenSSH's default certificate path for a private key path (`id_ed25519` -> `id_ed25519-cert.pub`).
pub fn certificate_path_for(private_key_path: &Path) -> PathBuf {
    let mut os = private_key_path.as_os_str().to_os_string();
    os.push("-cert.pub");
    PathBuf::from(os)
}

fn public_key_bits(key_data: &KeyData) -> Option<u32> {
    match key_data {
        KeyData::Ed25519(_) | KeyData::SkEd25519(_) | KeyData::SkEcdsaSha2NistP256(_) => Some(256),
        KeyData::Ecdsa(ec) => match ec.curve() {
            EcdsaCurve::NistP256 => Some(256),
            EcdsaCurve::NistP384 => Some(384),
            EcdsaCurve::NistP521 => Some(521),
        },
        KeyData::Rsa(rsa) => Some(rsa.key_size()),
        _ => None,
    }
}

fn write_key_file(
    path: &Path,
    bytes: &[u8],
    mode: u32,
    overwrite: bool,
) -> Result<(), KeyManagerError> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true);
    if overwrite {
        opts.create(true).truncate(true);
    } else {
        opts.create_new(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;

    let mut file = opts.open(path).map_err(|source| KeyManagerError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|source| KeyManagerError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
    }
    Ok(())
}

/// Pure-Rust RFC 1321 MD5 used solely for legacy OpenSSH `MD5:xx:xx:...` public-key display fingerprints.
fn md5(data: &[u8]) -> [u8; 16] {
    const SHIFTS: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76a_a478,
        0xe8c7_b756,
        0x2420_70db,
        0xc1bd_ceee,
        0xf57c_0faf,
        0x4787_c62a,
        0xa830_4613,
        0xfd46_9501,
        0x6980_98d8,
        0x8b44_f7af,
        0xffff_5bb1,
        0x895c_d7be,
        0x6b90_1122,
        0xfd98_7193,
        0xa679_438e,
        0x49b4_0821,
        0xf61e_2562,
        0xc040_b340,
        0x265e_5a51,
        0xe9b6_c7aa,
        0xd62f_105d,
        0x0244_1453,
        0xd8a1_e681,
        0xe7d3_fbc8,
        0x21e1_cde6,
        0xc337_07d6,
        0xf4d5_0d87,
        0x455a_14ed,
        0xa9e3_e905,
        0xfcef_a3f8,
        0x676f_02d9,
        0x8d2a_4c8a,
        0xfffa_3942,
        0x8771_f681,
        0x6d9d_6122,
        0xfde5_380c,
        0xa4be_ea44,
        0x4bde_cfa9,
        0xf6bb_4b60,
        0xbebf_bc70,
        0x289b_7ec6,
        0xeaa1_27fa,
        0xd4ef_3085,
        0x0488_1d05,
        0xd9d4_d039,
        0xe6db_99e5,
        0x1fa2_7cf8,
        0xc4ac_5665,
        0xf429_2244,
        0x432a_ff97,
        0xab94_23a7,
        0xfc93_a039,
        0x655b_59c3,
        0x8f0c_cc92,
        0xffef_f47d,
        0x8584_5dd1,
        0x6fa8_7e4f,
        0xfe2c_e6e0,
        0xa301_4314,
        0x4e08_11a1,
        0xf753_7e82,
        0xbd3a_f235,
        0x2ad7_d2bb,
        0xeb86_d391,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xefcd_ab89;
    let mut c0: u32 = 0x98ba_dcfe;
    let mut d0: u32 = 0x1032_5476;

    for chunk in padded.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (i, &word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            m[i] = u32::from_le_bytes(word);
        }

        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(SHIFTS[i]));
            a = temp;
        }

        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-keymgr-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn rfc1321_md5_vectors() {
        let hex = |bytes: &[u8]| -> String {
            md5(bytes).iter().fold(String::new(), |mut acc, b| {
                let _ = write!(acc, "{b:02x}");
                acc
            })
        };
        assert_eq!(hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(hex(b"message digest"), "f96b697d7cb7938d525a2f31aaf161d0");
        assert_eq!(
            hex(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"),
            "d174ab98d277d9f5a5611c2c9f419d9f"
        );
    }

    #[test]
    fn generates_ed25519_ecdsa_p256_p384_and_rsa_2048_with_and_without_passphrase() {
        for (spec, expected_alg, expected_bits, passphrase) in [
            (KeyAlgorithmSpec::Ed25519, "ssh-ed25519", 256, None),
            (
                KeyAlgorithmSpec::Ed25519,
                "ssh-ed25519",
                256,
                Some("hunter2-secret"),
            ),
            (
                KeyAlgorithmSpec::EcdsaP256,
                "ecdsa-sha2-nistp256",
                256,
                None,
            ),
            (
                KeyAlgorithmSpec::EcdsaP384,
                "ecdsa-sha2-nistp384",
                384,
                Some("p384-pass"),
            ),
            (KeyAlgorithmSpec::Rsa2048, "ssh-rsa", 2048, None),
        ] {
            let pair = SshKeyManager::generate(spec, "dev@pawsh", passphrase).unwrap();
            assert_eq!(pair.info.algorithm, expected_alg);
            assert_eq!(pair.info.key_bits, Some(expected_bits));
            assert_eq!(pair.info.comment, "dev@pawsh");
            assert!(pair.info.fingerprint_sha256.starts_with("SHA256:"));
            assert!(pair.info.fingerprint_md5.starts_with("MD5:"));
            assert_eq!(pair.info.fingerprint_md5.len(), 4 + 16 * 2 + 15);
            assert_eq!(pair.encrypted, passphrase.is_some());

            // Verify private key parses back cleanly and decrypts with passphrase if encrypted.
            let parsed_priv = PrivateKey::from_openssh(&*pair.private_key_openssh).unwrap();
            assert_eq!(parsed_priv.is_encrypted(), passphrase.is_some());
            if let Some(pw) = passphrase {
                let decrypted = parsed_priv.decrypt(pw).unwrap();
                assert_eq!(
                    decrypted
                        .public_key()
                        .fingerprint(HashAlg::Sha256)
                        .to_string(),
                    pair.info.fingerprint_sha256
                );
            }

            // Verify public key string inspection matches generated info.
            let inspected =
                SshKeyManager::inspect_public_key_str(&pair.public_key_openssh).unwrap();
            assert_eq!(inspected, pair.info);
        }
    }

    #[test]
    fn generates_and_saves_keys_with_overwrite_guard_and_inspects_encrypted_file() {
        let dir = temp_dir("save");
        let priv_path = dir.join("id_ed25519_test");
        let generated = SshKeyManager::generate_and_save(
            KeyAlgorithmSpec::Ed25519,
            &priv_path,
            "ops@example.com",
            Some("passphrase-123"),
            false,
        )
        .unwrap();

        assert!(priv_path.is_file());
        assert!(public_key_path_for(&priv_path).is_file());

        // Refuses overwrite when overwrite == false.
        let dup_err = SshKeyManager::generate_and_save(
            KeyAlgorithmSpec::Ed25519,
            &priv_path,
            "ops@example.com",
            None,
            false,
        )
        .unwrap_err();
        assert!(matches!(dup_err, KeyManagerError::AlreadyExists(_)));

        // Inspects encrypted private key on disk without needing passphrase.
        let file_info = SshKeyManager::inspect_private_key_file(&priv_path).unwrap();
        assert!(file_info.is_encrypted);
        assert_eq!(
            file_info.public_key.fingerprint_sha256,
            generated.info.fingerprint_sha256
        );
        assert_eq!(
            file_info.public_key.fingerprint_md5,
            generated.info.fingerprint_md5
        );
        assert_eq!(
            file_info.public_key_path,
            Some(public_key_path_for(&priv_path))
        );

        let listed = SshKeyManager::list_ssh_dir_keys(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path, priv_path);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn authorized_keys_append_is_idempotent_across_comments_and_options() {
        let k1 = SshKeyManager::generate(KeyAlgorithmSpec::Ed25519, "alice@laptop", None).unwrap();
        let pub1 = PublicKey::from_openssh(&k1.public_key_openssh).unwrap();

        // Append into empty file.
        let (content1, out1) = append_authorized_key_idempotent("", &pub1).unwrap();
        assert_eq!(out1, CopyIdOutcome::Added);
        assert!(content1.ends_with('\n'));

        // Re-adding same key with a different comment is a no-op.
        let pub1_recomment = PublicKey::new(pub1.key_data().clone(), "other-comment");
        let (content2, out2) =
            append_authorized_key_idempotent(&content1, &pub1_recomment).unwrap();
        assert_eq!(out2, CopyIdOutcome::AlreadyPresent);
        assert_eq!(content2, content1);

        // Recognizing key preceded by authorized_keys options.
        let with_opts = format!(
            "no-port-forwarding,from=\"10.0.0.0/8\" {}\n",
            pub1.to_openssh().unwrap()
        );
        assert!(authorized_keys_contains_key(&with_opts, &pub1));

        // Appending a second distinct key preserves existing entries without missing newline.
        let k2 = SshKeyManager::generate(KeyAlgorithmSpec::Ed25519, "bob@work", None).unwrap();
        let pub2 = PublicKey::from_openssh(&k2.public_key_openssh).unwrap();
        let no_trailing_nl = content1.trim_end_matches('\n');
        let (content3, out3) = append_authorized_key_idempotent(no_trailing_nl, &pub2).unwrap();
        assert_eq!(out3, CopyIdOutcome::Added);
        assert_eq!(content3.lines().count(), 2);
    }
}
