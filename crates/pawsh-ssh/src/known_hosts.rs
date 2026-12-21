use crate::ssh_config::glob_match_ci;
use russh::keys::PublicKeyOrCertificate;
use ssh_key::certificate::CertType;
use ssh_key::known_hosts::{Entry, HostPatterns, Marker};
use ssh_key::{Certificate, Fingerprint, HashAlg, PublicKey};
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Outcome of verifying a server's host key against `known_hosts` (legacy string-fingerprint API).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KnownHostMatch {
    /// Host key matches an existing trusted entry.
    Matched,
    /// No entry exists yet for this host/port.
    Unknown,
    /// Host exists in `known_hosts`, but presented a different key fingerprint.
    Mismatch { expected_fingerprint: String },
    /// Host key matched an `@revoked` entry in `known_hosts` and MUST be rejected.
    Revoked,
}

/// Rich outcome of verifying a server's [`ssh_key::PublicKey`] or [`ssh_key::Certificate`]
/// against `known_hosts` (including `@cert-authority` and `@revoked` markers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostKeyVerification {
    /// Host key (or CA-signed host certificate) matches a trusted entry in `known_hosts`.
    Trusted,
    /// No entry exists yet for this host/port.
    Unknown {
        fingerprint: String,
        key_type: String,
    },
    /// Host exists in `known_hosts`, but presented a different key fingerprint.
    Mismatch {
        expected_fingerprint: String,
        actual_fingerprint: String,
        key_type: String,
    },
    /// Host key or signing CA key matched an `@revoked` entry and MUST be rejected unconditionally.
    Revoked {
        fingerprint: String,
        key_type: String,
    },
    /// Server presented an OpenSSH host certificate that failed CA/validity/principal verification.
    CertificateInvalid {
        reason: String,
        fingerprint: String,
        key_type: String,
    },
}

/// Errors returned while reading or updating `known_hosts`.
#[derive(Debug, Error)]
pub enum KnownHostsError {
    #[error("I/O error accessing known_hosts at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid host key format: {0}")]
    InvalidKey(String),
}

/// Loads, verifies, and appends OpenSSH `~/.ssh/known_hosts` entries with SHA-256 fingerprints.
#[derive(Clone, Debug)]
pub struct KnownHostsStore {
    path: PathBuf,
}

impl KnownHostsStore {
    /// Returns the default `~/.ssh/known_hosts` location.
    pub fn default_path() -> Option<PathBuf> {
        dirs::home_dir().map(|h| h.join(".ssh").join("known_hosts"))
    }

    /// Creates a store backed by the default `~/.ssh/known_hosts` path.
    pub fn default_store() -> Self {
        let path = Self::default_path().unwrap_or_else(|| PathBuf::from("known_hosts"));
        Self { path }
    }

    /// Creates a store backed by an explicit path (useful for tests).
    pub fn at_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Computes the standard OpenSSH SHA-256 fingerprint string (`SHA256:...`) for a public key.
    pub fn fingerprint_sha256(key: &PublicKey) -> String {
        key.fingerprint(HashAlg::Sha256).to_string()
    }

    /// Formats the canonical OpenSSH host token: `host` for port 22, `[host]:port` otherwise.
    pub fn format_host_token(host: &str, port: u16) -> String {
        if port == 22 {
            host.to_string()
        } else {
            format!("[{host}]:{port}")
        }
    }

    /// Returns `true` if `known_hosts` contains at least one `@cert-authority` entry matching `(host, port)`.
    pub fn has_cert_authority_for(&self, host: &str, port: u16) -> bool {
        let Ok(contents) = std::fs::read_to_string(&self.path) else {
            return false;
        };
        contents.lines().any(|raw_line| {
            parse_known_hosts_entry(raw_line).is_some_and(|entry| {
                entry.marker() == Some(&Marker::CertAuthority)
                    && host_patterns_match(entry.host_patterns(), host, port)
            })
        })
    }

    /// Verifies a server's [`PublicKeyOrCertificate`] against `known_hosts`, honoring `@revoked`
    /// markers first, `@cert-authority` host certificates second, and standard host key entries third.
    pub fn verify_server_key(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKeyOrCertificate,
    ) -> Result<HostKeyVerification, KnownHostsError> {
        match server_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                self.verify_public_key(host, port, key)
            }
            PublicKeyOrCertificate::Certificate(cert) => {
                self.verify_certificate(host, port, cert, None)
            }
        }
    }

    /// Verifies a server's OpenSSH host [`Certificate`] against `@revoked` and `@cert-authority`
    /// markers in `known_hosts`, checking revocation, certificate type (`Host`), critical options,
    /// principal hostname match, CA trust, cryptographic signature, and validity time window.
    ///
    /// Pass `now_unix: None` to use the current system wall clock, or `Some(ts)` for deterministic tests.
    pub fn verify_certificate(
        &self,
        host: &str,
        port: u16,
        cert: &Certificate,
        now_unix: Option<u64>,
    ) -> Result<HostKeyVerification, KnownHostsError> {
        let host_pubkey = PublicKey::new(cert.public_key().clone(), "");
        let key_type = cert.algorithm().as_str().to_string();
        let host_fp = Self::fingerprint_sha256(&host_pubkey);
        let ca_fp = cert.signature_key().fingerprint(HashAlg::Sha256);

        let contents = match std::fs::read_to_string(&self.path) {
            Ok(c) => c,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(HostKeyVerification::Unknown {
                    fingerprint: host_fp,
                    key_type,
                });
            }
            Err(source) => {
                return Err(KnownHostsError::Io {
                    path: self.path.clone(),
                    source,
                });
            }
        };

        let mut trusted_cas: Vec<Fingerprint> = Vec::new();
        for raw_line in contents.lines() {
            let Some(entry) = parse_known_hosts_entry(raw_line) else {
                continue;
            };
            if !host_patterns_match(entry.host_patterns(), host, port) {
                continue;
            }
            match entry.marker() {
                Some(Marker::Revoked) => {
                    let entry_fp = Self::fingerprint_sha256(entry.public_key());
                    let entry_fp_typed = entry.public_key().fingerprint(HashAlg::Sha256);
                    if entry_fp == host_fp || entry_fp_typed == ca_fp {
                        return Ok(HostKeyVerification::Revoked {
                            fingerprint: host_fp,
                            key_type,
                        });
                    }
                }
                Some(Marker::CertAuthority) => {
                    trusted_cas.push(entry.public_key().fingerprint(HashAlg::Sha256));
                }
                None => {}
            }
        }

        if cert.cert_type() != CertType::Host {
            return Ok(HostKeyVerification::CertificateInvalid {
                reason: "certificate is not an OpenSSH host certificate".to_string(),
                fingerprint: host_fp,
                key_type,
            });
        }

        if !cert.critical_options().is_empty() {
            return Ok(HostKeyVerification::CertificateInvalid {
                reason: "host certificate contains unsupported critical options".to_string(),
                fingerprint: host_fp,
                key_type,
            });
        }

        let principals = cert.valid_principals();
        let principal_ok = principals.is_empty()
            || principals
                .iter()
                .any(|p| p.eq_ignore_ascii_case(host) || glob_match_ci(p, host));
        if !principal_ok {
            return Ok(HostKeyVerification::CertificateInvalid {
                reason: format!("host certificate principals {principals:?} do not match '{host}'"),
                fingerprint: host_fp,
                key_type,
            });
        }

        let unix_now = now_unix.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        });

        if !trusted_cas.is_empty() {
            if cert.validate_at(unix_now, &trusted_cas).is_ok() {
                return Ok(HostKeyVerification::Trusted);
            }
            // If the signing CA was actually one of our trusted CAs, surface a specific validity/signature error.
            if trusted_cas.iter().any(|fp| fp == &ca_fp) {
                let reason = if unix_now < cert.valid_after() {
                    "host certificate is not yet valid".to_string()
                } else if unix_now >= cert.valid_before() {
                    "host certificate has expired".to_string()
                } else {
                    "host certificate signature verification failed".to_string()
                };
                return Ok(HostKeyVerification::CertificateInvalid {
                    reason,
                    fingerprint: host_fp,
                    key_type,
                });
            }
        }

        // Fall back to verifying the underlying host public key against non-marker entries.
        self.verify_public_key(host, port, &host_pubkey)
    }

    /// Verifies a server's [`PublicKey`] against stored `known_hosts` entries (honoring `@revoked`).
    pub fn verify_public_key(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKey,
    ) -> Result<HostKeyVerification, KnownHostsError> {
        let key_type = server_key.algorithm().as_str().to_string();
        let actual_fingerprint = Self::fingerprint_sha256(server_key);
        match self.verify(host, port, &key_type, &actual_fingerprint)? {
            KnownHostMatch::Matched => Ok(HostKeyVerification::Trusted),
            KnownHostMatch::Revoked => Ok(HostKeyVerification::Revoked {
                fingerprint: actual_fingerprint,
                key_type,
            }),
            KnownHostMatch::Unknown => Ok(HostKeyVerification::Unknown {
                fingerprint: actual_fingerprint,
                key_type,
            }),
            KnownHostMatch::Mismatch {
                expected_fingerprint,
            } => Ok(HostKeyVerification::Mismatch {
                expected_fingerprint,
                actual_fingerprint,
                key_type,
            }),
        }
    }

    /// Verifies a server host key's SHA-256 fingerprint against stored entries.
    ///
    /// Always checks `@revoked` entries first so a revoked key is never trusted even if an older
    /// matching entry also exists in the file.
    pub fn verify(
        &self,
        host: &str,
        port: u16,
        key_type: &str,
        fingerprint_sha256: &str,
    ) -> Result<KnownHostMatch, KnownHostsError> {
        let contents = match std::fs::read_to_string(&self.path) {
            Ok(c) => c,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(KnownHostMatch::Unknown);
            }
            Err(source) => {
                return Err(KnownHostsError::Io {
                    path: self.path.clone(),
                    source,
                });
            }
        };

        let mut matched_trusted = false;
        let mut same_alg_expected: Option<String> = None;
        let mut any_alg_expected: Option<String> = None;

        for raw_line in contents.lines() {
            let Some(entry) = parse_known_hosts_entry(raw_line) else {
                continue;
            };
            if !host_patterns_match(entry.host_patterns(), host, port) {
                continue;
            }

            let stored_key = entry.public_key();
            let stored_fp = Self::fingerprint_sha256(stored_key);
            let stored_alg_val = stored_key.algorithm();
            let stored_alg = stored_alg_val.as_str();

            match entry.marker() {
                Some(Marker::Revoked) => {
                    if stored_fp == fingerprint_sha256
                        && (key_type.is_empty() || stored_alg == key_type)
                    {
                        return Ok(KnownHostMatch::Revoked);
                    }
                    continue;
                }
                Some(Marker::CertAuthority) => {
                    // `@cert-authority` trusts certificates signed by this CA, not the bare CA key.
                    continue;
                }
                None => {}
            }

            if stored_fp == fingerprint_sha256 && (key_type.is_empty() || stored_alg == key_type) {
                matched_trusted = true;
            } else {
                if stored_alg == key_type && same_alg_expected.is_none() {
                    same_alg_expected = Some(stored_fp.clone());
                }
                if any_alg_expected.is_none() {
                    any_alg_expected = Some(stored_fp);
                }
            }
        }

        if matched_trusted {
            Ok(KnownHostMatch::Matched)
        } else if let Some(expected_fingerprint) = same_alg_expected.or(any_alg_expected) {
            Ok(KnownHostMatch::Mismatch {
                expected_fingerprint,
            })
        } else {
            Ok(KnownHostMatch::Unknown)
        }
    }

    /// Trusts and appends a server [`PublicKey`] to `known_hosts`, creating parent directories
    /// with `0700` permissions on Unix if missing.
    pub fn trust_and_append(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKey,
    ) -> Result<(), KnownHostsError> {
        let clean_key = PublicKey::new(server_key.key_data().clone(), "");
        let openssh = clean_key
            .to_openssh()
            .map_err(|e| KnownHostsError::InvalidKey(e.to_string()))?;
        let host_token = Self::format_host_token(host, port);
        self.append_line(&format!("{host_token} {openssh}"))
    }

    /// Replaces any conflicting entries for `(host, port)` and writes the new trusted [`PublicKey`].
    pub fn replace_host_key(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKey,
    ) -> Result<(), KnownHostsError> {
        let clean_key = PublicKey::new(server_key.key_data().clone(), "");
        let openssh = clean_key
            .to_openssh()
            .map_err(|e| KnownHostsError::InvalidKey(e.to_string()))?;
        let host_token = Self::format_host_token(host, port);
        let new_line = format!("{host_token} {openssh}");

        self.ensure_parent_dir()?;

        let mut kept_lines: Vec<String> = Vec::new();
        if let Ok(existing) = std::fs::read_to_string(&self.path) {
            for raw_line in existing.lines() {
                if let Some(entry) = parse_known_hosts_entry(raw_line)
                    && entry.marker().is_none()
                    && host_patterns_match(entry.host_patterns(), host, port)
                {
                    // Drop conflicting host entries for this host/port.
                    continue;
                }
                kept_lines.push(raw_line.to_string());
            }
        }
        kept_lines.push(new_line);

        let mut content = kept_lines.join("\n");
        content.push('\n');

        let tmp_path = unique_sibling_tmp_path(&self.path);
        let write_result: std::io::Result<()> = (|| {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut f = opts.open(&tmp_path)?;
            f.write_all(content.as_bytes())?;
            f.sync_all()?;
            Ok(())
        })();

        if let Err(source) = write_result {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(KnownHostsError::Io {
                path: tmp_path,
                source,
            });
        }

        if let Err(source) = rename_replacing(&tmp_path, &self.path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(KnownHostsError::Io {
                path: self.path.clone(),
                source,
            });
        }
        Ok(())
    }

    /// Appends a newly trusted host key to `known_hosts` (validating the OpenSSH key fields).
    pub fn record(
        &self,
        host: &str,
        port: u16,
        key_type: &str,
        public_key_base64: &str,
    ) -> Result<(), KnownHostsError> {
        let key_str = format!("{} {}", key_type.trim(), public_key_base64.trim());
        let parsed = PublicKey::from_openssh(&key_str)
            .map_err(|e| KnownHostsError::InvalidKey(e.to_string()))?;
        self.trust_and_append(host, port, &parsed)
    }

    fn ensure_parent_dir(&self) -> Result<(), KnownHostsError> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
            && !parent.exists()
        {
            std::fs::create_dir_all(parent).map_err(|source| KnownHostsError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let perms = std::fs::Permissions::from_mode(0o700);
                std::fs::set_permissions(parent, perms).map_err(|source| KnownHostsError::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
            }
        }
        Ok(())
    }

    fn append_line(&self, line: &str) -> Result<(), KnownHostsError> {
        self.ensure_parent_dir()?;

        let mut opts = OpenOptions::new();
        opts.read(true).append(true).create(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }

        let mut file = opts
            .open(&self.path)
            .map_err(|source| KnownHostsError::Io {
                path: self.path.clone(),
                source,
            })?;

        let mut needs_leading_newline = false;
        let len = file
            .metadata()
            .map_err(|source| KnownHostsError::Io {
                path: self.path.clone(),
                source,
            })?
            .len();
        if len > 0 {
            let mut last = [0u8; 1];
            if file.seek(SeekFrom::End(-1)).is_ok() && file.read_exact(&mut last).is_ok() {
                needs_leading_newline = last[0] != b'\n';
            }
        }

        file.seek(SeekFrom::End(0))
            .map_err(|source| KnownHostsError::Io {
                path: self.path.clone(),
                source,
            })?;

        if needs_leading_newline {
            file.write_all(b"\n")
                .map_err(|source| KnownHostsError::Io {
                    path: self.path.clone(),
                    source,
                })?;
        }
        file.write_all(line.as_bytes())
            .and_then(|()| file.write_all(b"\n"))
            .and_then(|()| file.flush())
            .map_err(|source| KnownHostsError::Io {
                path: self.path.clone(),
                source,
            })?;
        Ok(())
    }
}

fn unique_sibling_tmp_path(target: &Path) -> PathBuf {
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("known_hosts");
    let tmp_name = format!(".{file_name}.tmp.{pid}.{seq}");
    match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

fn rename_replacing(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) if to.exists() => {
            std::fs::remove_file(to)?;
            std::fs::rename(from, to)
        }
        Err(err) => Err(err),
    }
}

fn parse_known_hosts_entry(raw_line: &str) -> Option<Entry> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    match Entry::from_str(trimmed) {
        Ok(entry) => Some(entry),
        Err(err) => {
            tracing::debug!(?err, "skipping unsupported or malformed known_hosts line");
            None
        }
    }
}

fn host_patterns_match(patterns: &HostPatterns, host: &str, port: u16) -> bool {
    match patterns {
        HostPatterns::Patterns(list) => match_plain_patterns(list, host, port),
        HostPatterns::HashedName { salt, hash } => {
            let token = KnownHostsStore::format_host_token(host, port);
            if hmac_sha1(salt, token.as_bytes()) == *hash {
                return true;
            }
            let lower = token.to_ascii_lowercase();
            lower != token && hmac_sha1(salt, lower.as_bytes()) == *hash
        }
    }
}

fn match_plain_patterns(patterns: &[String], host: &str, port: u16) -> bool {
    let canonical = KnownHostsStore::format_host_token(host, port);
    let bracketed_22 = if port == 22 {
        Some(format!("[{host}]:22"))
    } else {
        None
    };

    let matches_target = |pat: &str| -> bool {
        if glob_match_ci(pat, &canonical) {
            return true;
        }
        if let Some(ref b22) = bracketed_22
            && glob_match_ci(pat, b22)
        {
            return true;
        }
        false
    };

    let mut positive = false;
    for pat in patterns {
        if let Some(neg) = pat.strip_prefix('!') {
            if matches_target(neg) {
                return false;
            }
        } else if matches_target(pat) {
            positive = true;
        }
    }
    positive
}

/// FIPS 180-4 SHA-1 used solely for OpenSSH `known_hosts` `|1|salt|hash` hostname matching.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, &word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// RFC 2104 HMAC-SHA1 used for matching OpenSSH `|1|salt|hash` hashed hostnames in `known_hosts`.
fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut block_key = [0u8; 64];
    if key.len() > 64 {
        let digest = sha1(key);
        block_key[..20].copy_from_slice(&digest);
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }

    let mut inner_input = Vec::with_capacity(64 + message.len());
    for &b in &block_key {
        inner_input.push(b ^ 0x36);
    }
    inner_input.extend_from_slice(message);
    let inner_hash = sha1(&inner_input);

    let mut outer_input = [0u8; 64 + 20];
    for (i, &b) in block_key.iter().enumerate() {
        outer_input[i] = b ^ 0x5c;
    }
    outer_input[64..].copy_from_slice(&inner_hash);
    sha1(&outer_input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    const KEY_A_OPENSSH: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ";
    const KEY_B_OPENSSH: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF";

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-known-hosts-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unknown_trust_trusted_and_mismatch_flow() {
        let dir = unique_temp_dir("flow");
        let ssh_dir = dir.join(".ssh");
        let kh_path = ssh_dir.join("known_hosts");
        let store = KnownHostsStore::at_path(&kh_path);

        let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
        let key_b = PublicKey::from_openssh(KEY_B_OPENSSH).unwrap();
        let fp_a = KnownHostsStore::fingerprint_sha256(&key_a);
        let fp_b = KnownHostsStore::fingerprint_sha256(&key_b);
        assert_ne!(fp_a, fp_b);
        assert!(fp_a.starts_with("SHA256:"));

        // 1. Missing file => Unknown
        assert_eq!(
            store
                .verify_public_key("server.example.com", 22, &key_a)
                .unwrap(),
            HostKeyVerification::Unknown {
                fingerprint: fp_a.clone(),
                key_type: "ssh-ed25519".to_string(),
            }
        );

        // 2. Trust and append creates parent dir with 0700 on Unix
        store
            .trust_and_append("server.example.com", 22, &key_a)
            .unwrap();
        assert!(kh_path.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&ssh_dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        // 3. Verify same key => Trusted
        assert_eq!(
            store
                .verify_public_key("server.example.com", 22, &key_a)
                .unwrap(),
            HostKeyVerification::Trusted
        );

        // 4. Verify different key => Mismatch
        assert_eq!(
            store
                .verify_public_key("server.example.com", 22, &key_b)
                .unwrap(),
            HostKeyVerification::Mismatch {
                expected_fingerprint: fp_a,
                actual_fingerprint: fp_b,
                key_type: "ssh-ed25519".to_string(),
            }
        );

        // 5. Replace key updates file cleanly so key_b is now Trusted
        store
            .replace_host_key("server.example.com", 22, &key_b)
            .unwrap();
        assert_eq!(
            store
                .verify_public_key("server.example.com", 22, &key_b)
                .unwrap(),
            HostKeyVerification::Trusted
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_standard_port_bracket_format_and_isolation() {
        let dir = unique_temp_dir("port");
        let kh_path = dir.join("known_hosts");
        let store = KnownHostsStore::at_path(&kh_path);

        let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
        store
            .trust_and_append("bastion.local", 2222, &key_a)
            .unwrap();

        let contents = fs::read_to_string(&kh_path).unwrap();
        assert!(contents.starts_with("[bastion.local]:2222 ssh-ed25519 "));

        // Port 2222 matches, port 22 does NOT match
        assert_eq!(
            store
                .verify_public_key("bastion.local", 2222, &key_a)
                .unwrap(),
            HostKeyVerification::Trusted
        );
        assert!(matches!(
            store
                .verify_public_key("bastion.local", 22, &key_a)
                .unwrap(),
            HostKeyVerification::Unknown { .. }
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn supports_comma_lists_markers_skip_and_hashed_hostnames() {
        let dir = unique_temp_dir("hashed");
        let kh_path = dir.join("known_hosts");
        let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
        let key_b = PublicKey::from_openssh(KEY_B_OPENSSH).unwrap();

        // Standard OpenSSH HMAC-SHA1 vector for `example.com` (same vector verified by russh).
        let file_content = format!(
            "# comment line\n\
             @cert-authority *.ca.example {KEY_A_OPENSSH}\n\
             @revoked revoked.example {KEY_A_OPENSSH}\n\
             web.example.org,10.0.0.5 {KEY_A_OPENSSH}\n\
             |1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak= {KEY_B_OPENSSH}\n"
        );
        fs::write(&kh_path, file_content).unwrap();

        let store = KnownHostsStore::at_path(&kh_path);

        // Comma-separated plain entries
        assert_eq!(
            store
                .verify_public_key("web.example.org", 22, &key_a)
                .unwrap(),
            HostKeyVerification::Trusted
        );
        assert_eq!(
            store.verify_public_key("10.0.0.5", 22, &key_a).unwrap(),
            HostKeyVerification::Trusted
        );

        // Hashed hostname matches example.com
        assert_eq!(
            store.verify_public_key("example.com", 22, &key_b).unwrap(),
            HostKeyVerification::Trusted
        );
        assert!(matches!(
            store.verify_public_key("example.com", 22, &key_a).unwrap(),
            HostKeyVerification::Mismatch { .. }
        ));

        // `@cert-authority` does not trust the bare CA key directly, while `@revoked` actively rejects.
        assert!(matches!(
            store
                .verify_public_key("app.ca.example", 22, &key_a)
                .unwrap(),
            HostKeyVerification::Unknown { .. }
        ));
        assert!(matches!(
            store
                .verify_public_key("revoked.example", 22, &key_a)
                .unwrap(),
            HostKeyVerification::Revoked { .. }
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verifies_cert_authority_host_certificates_and_revoked_markers() {
        use ssh_key::{Algorithm, PrivateKey, certificate};

        let dir = unique_temp_dir("cert-auth");
        let kh_path = dir.join("known_hosts");
        let mut rng = russh::keys::key::safe_rng();

        let ca_priv = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
        let other_ca_priv = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();
        let host_priv = PrivateKey::random(&mut rng, Algorithm::Ed25519).unwrap();

        let now = 1_700_000_500u64;
        let mut builder = certificate::Builder::new_with_random_nonce(
            &mut rng,
            host_priv.public_key(),
            1_700_000_000,
            1_700_010_000,
        )
        .unwrap();
        builder.serial(1).unwrap();
        builder.key_id("app.ca.example-host").unwrap();
        builder.cert_type(CertType::Host).unwrap();
        builder.valid_principal("app.ca.example").unwrap();
        let host_cert = builder.sign(&ca_priv).unwrap();

        let ca_pub_str = ca_priv.public_key().to_openssh().unwrap();
        let content = format!("@cert-authority *.ca.example {ca_pub_str}\n");
        fs::write(&kh_path, &content).unwrap();

        let store = KnownHostsStore::at_path(&kh_path);

        // 1. Valid host certificate within window for matching principal -> Trusted
        assert_eq!(
            store
                .verify_certificate("app.ca.example", 22, &host_cert, Some(now))
                .unwrap(),
            HostKeyVerification::Trusted
        );

        // 2. Expired certificate -> CertificateInvalid
        assert!(matches!(
            store
                .verify_certificate("app.ca.example", 22, &host_cert, Some(1_800_000_000))
                .unwrap(),
            HostKeyVerification::CertificateInvalid { .. }
        ));

        // 3. Principal mismatch -> CertificateInvalid
        assert!(matches!(
            store
                .verify_certificate("other.ca.example", 22, &host_cert, Some(now))
                .unwrap(),
            HostKeyVerification::CertificateInvalid { .. }
        ));

        // 4. Certificate signed by an untrusted CA -> Unknown
        let mut bad_builder = certificate::Builder::new_with_random_nonce(
            &mut rng,
            host_priv.public_key(),
            1_700_000_000,
            1_700_010_000,
        )
        .unwrap();
        bad_builder.cert_type(CertType::Host).unwrap();
        bad_builder.valid_principal("app.ca.example").unwrap();
        let untrusted_cert = bad_builder.sign(&other_ca_priv).unwrap();
        assert!(matches!(
            store
                .verify_certificate("app.ca.example", 22, &untrusted_cert, Some(now))
                .unwrap(),
            HostKeyVerification::Unknown { .. }
        ));

        // 5. Revoking the host key overrides @cert-authority trust -> Revoked
        let host_pub_str = host_priv.public_key().to_openssh().unwrap();
        fs::write(
            &kh_path,
            format!("{content}@revoked *.ca.example {host_pub_str}\n"),
        )
        .unwrap();
        assert!(matches!(
            store
                .verify_certificate("app.ca.example", 22, &host_cert, Some(now))
                .unwrap(),
            HostKeyVerification::Revoked { .. }
        ));

        // 6. Revoking the CA key also revokes certificates signed by that CA -> Revoked
        fs::write(&kh_path, format!("{content}@revoked * {ca_pub_str}\n")).unwrap();
        assert!(matches!(
            store
                .verify_certificate("app.ca.example", 22, &host_cert, Some(now))
                .unwrap(),
            HostKeyVerification::Revoked { .. }
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_record_and_verify_string_api_works() {
        let dir = unique_temp_dir("legacy");
        let kh_path = dir.join("known_hosts");
        let store = KnownHostsStore::at_path(&kh_path);

        let key_a = PublicKey::from_openssh(KEY_A_OPENSSH).unwrap();
        let fp_a = KnownHostsStore::fingerprint_sha256(&key_a);
        let b64_a = KEY_A_OPENSSH.split_whitespace().nth(1).unwrap();

        assert_eq!(
            store
                .verify("legacy.local", 22, "ssh-ed25519", &fp_a)
                .unwrap(),
            KnownHostMatch::Unknown
        );
        store
            .record("legacy.local", 22, "ssh-ed25519", b64_a)
            .unwrap();
        assert_eq!(
            store
                .verify("legacy.local", 22, "ssh-ed25519", &fp_a)
                .unwrap(),
            KnownHostMatch::Matched
        );
        assert_eq!(
            store
                .verify("legacy.local", 22, "ssh-ed25519", "SHA256:wrong")
                .unwrap(),
            KnownHostMatch::Mismatch {
                expected_fingerprint: fp_a,
            }
        );

        // Malformed key is rejected cleanly
        assert!(matches!(
            store.record("legacy.local", 22, "ssh-ed25519", "not-valid-base64!!!"),
            Err(KnownHostsError::InvalidKey(_))
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rfc2202_hmac_sha1_vector() {
        // RFC 2202 Test Case 2: key = "Jefe", data = "what do ya want for nothing?"
        let digest = hmac_sha1(b"Jefe", b"what do ya want for nothing?");
        let hex: String = digest.iter().fold(String::new(), |mut acc, b| {
            let _ = std::fmt::Write::write_fmt(&mut acc, format_args!("{b:02x}"));
            acc
        });
        assert_eq!(hex, "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
    }
}
