use crate::ssh_config::glob_match_ci;
use crate::types::{HostKeyStatus, SshProfile, StrictHostKeyChecking};
use parking_lot::Mutex;
use russh::keys::PublicKeyOrCertificate;
use ssh_key::certificate::CertType;
use ssh_key::known_hosts::{HostPatterns, Marker};
use ssh_key::{Certificate, Fingerprint, HashAlg, PublicKey};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

/// Maximum number of distinct `known_hosts` file paths retained in the process-wide cache.
const MAX_CACHED_KNOWN_HOSTS_FILES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    mtime: Option<SystemTime>,
    len: u64,
}

#[derive(Clone, Debug)]
struct DecodedKeyInfo {
    algorithm: String,
    fingerprint_str: String,
    fingerprint: Fingerprint,
}

struct CachedKnownHostEntry {
    marker: Option<Marker>,
    host_patterns: HostPatterns,
    raw_key_tail: String,
    decoded_key: OnceLock<Option<DecodedKeyInfo>>,
}

impl CachedKnownHostEntry {
    fn matches_target(&self, target: &HostMatchTarget) -> bool {
        host_patterns_match_target(&self.host_patterns, target)
    }

    fn decoded_key(&self) -> Option<&DecodedKeyInfo> {
        self.decoded_key
            .get_or_init(|| decode_key_tail(&self.raw_key_tail))
            .as_ref()
    }
}

struct CachedKnownHostsFile {
    stamp: FileStamp,
    entries: Vec<CachedKnownHostEntry>,
    has_any_cert_authority: bool,
}

static KNOWN_HOSTS_CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<CachedKnownHostsFile>>>> =
    OnceLock::new();

fn known_hosts_cache() -> &'static Mutex<HashMap<PathBuf, Arc<CachedKnownHostsFile>>> {
    KNOWN_HOSTS_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn invalidate_known_hosts_cache(path: &Path) {
    if let Some(cache) = KNOWN_HOSTS_CACHE.get() {
        cache.lock().remove(path);
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_CACHE_MISSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static TEST_KEY_DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct HostMatchTarget {
    canonical: String,
    canonical_lower: Option<String>,
    bracketed_22: Option<String>,
}

impl HostMatchTarget {
    fn new(host: &str, port: u16) -> Self {
        let canonical = KnownHostsStore::format_host_token(host, port);
        let lower = canonical.to_ascii_lowercase();
        let canonical_lower = (lower != canonical).then_some(lower);
        let bracketed_22 = (port == 22).then(|| format!("[{host}]:22"));
        Self {
            canonical,
            canonical_lower,
            bracketed_22,
        }
    }
}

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

/// Action decided after applying [`StrictHostKeyChecking`] to a host-key verification result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostKeyPolicyOutcome {
    /// Host key is already trusted; allow connection without prompting.
    Accept,
    /// Unknown host key accepted automatically under `StrictHostKeyChecking=accept-new`;
    /// caller should persist it to the primary writable `UserKnownHostsFile`.
    AcceptAndSaveNew,
    /// Host-key check bypassed under `StrictHostKeyChecking=no`; caller MUST emit a loud warning.
    BypassWithWarning {
        fingerprint: String,
        key_type: String,
    },
    /// Prompt the user interactively (`StrictHostKeyChecking=ask`).
    Prompt {
        host: String,
        port: u16,
        key_type: String,
        fingerprint: String,
        status: HostKeyStatus,
    },
    /// Reject the connection automatically without prompting.
    Reject { reason: String },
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

/// Loads, verifies, and appends OpenSSH `known_hosts` entries across `UserKnownHostsFile`,
/// read-only `GlobalKnownHostsFile`, `HostKeyAlias`, and `StrictHostKeyChecking` modes.
#[derive(Clone, Debug)]
pub struct KnownHostsStore {
    user_files: Vec<PathBuf>,
    global_files: Vec<PathBuf>,
    host_key_alias: Option<String>,
    strict_checking: StrictHostKeyChecking,
}

impl KnownHostsStore {
    /// Returns the default `~/.ssh/known_hosts` location.
    pub fn default_path() -> Option<PathBuf> {
        dirs::home_dir().map(|h| h.join(".ssh").join("known_hosts"))
    }

    /// Creates a store backed by the default `~/.ssh/known_hosts` path.
    pub fn default_store() -> Self {
        let path = Self::default_path().unwrap_or_else(|| PathBuf::from("known_hosts"));
        Self::at_path(path)
    }

    /// Creates a store backed by a single explicit writable path (useful for tests).
    pub fn at_path(path: impl Into<PathBuf>) -> Self {
        Self {
            user_files: vec![path.into()],
            global_files: Vec::new(),
            host_key_alias: None,
            strict_checking: StrictHostKeyChecking::Ask,
        }
    }

    /// Creates a store backed by explicit `UserKnownHostsFile` (read/write) and
    /// `GlobalKnownHostsFile` (read-only) path lists.
    pub fn with_files(user_files: Vec<PathBuf>, global_files: Vec<PathBuf>) -> Self {
        Self {
            user_files,
            global_files,
            host_key_alias: None,
            strict_checking: StrictHostKeyChecking::Ask,
        }
    }

    /// Configures an OpenSSH `HostKeyAlias` used for `known_hosts` lookup and storage.
    pub fn with_host_key_alias(mut self, alias: Option<&str>) -> Self {
        self.host_key_alias = alias
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        self
    }

    /// Configures the OpenSSH `StrictHostKeyChecking` policy (`ask`, `yes`, `accept-new`, `no`).
    pub const fn with_strict_checking(mut self, mode: StrictHostKeyChecking) -> Self {
        self.strict_checking = mode;
        self
    }

    /// Derives a profile-specific [`KnownHostsStore`] honoring `UserKnownHostsFile`,
    /// `GlobalKnownHostsFile`, `HostKeyAlias`, and `StrictHostKeyChecking` while falling back
    /// to `self`'s configured files when the profile leaves file lists unset.
    pub fn for_profile(&self, profile: &SshProfile) -> Self {
        let home_dir = dirs::home_dir();
        let user_files = match &profile.user_known_hosts_files {
            Some(files) => files
                .iter()
                .map(|p| pawsh_core::fs::expand_tilde_with_home(p, home_dir.as_deref()))
                .collect(),
            None => self.user_files.clone(),
        };
        let global_files = match &profile.global_known_hosts_files {
            Some(files) => files
                .iter()
                .map(|p| pawsh_core::fs::expand_tilde_with_home(p, home_dir.as_deref()))
                .collect(),
            None => self.global_files.clone(),
        };
        let host_key_alias = profile
            .host_key_alias
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| self.host_key_alias.clone());

        Self {
            user_files,
            global_files,
            host_key_alias,
            strict_checking: profile.strict_host_key_checking,
        }
    }

    /// Returns the primary writable `known_hosts` file path (or an empty path when
    /// `UserKnownHostsFile none` is configured).
    pub fn path(&self) -> &Path {
        self.user_files
            .first()
            .map_or_else(|| Path::new(""), PathBuf::as_path)
    }

    pub fn user_files(&self) -> &[PathBuf] {
        &self.user_files
    }

    pub fn global_files(&self) -> &[PathBuf] {
        &self.global_files
    }

    pub fn host_key_alias(&self) -> Option<&str> {
        self.host_key_alias.as_deref()
    }

    pub const fn strict_checking(&self) -> StrictHostKeyChecking {
        self.strict_checking
    }

    /// Resolves the `(host, port)` pair used for `known_hosts` lookups and writes.
    ///
    /// When `HostKeyAlias` is configured, OpenSSH looks up and stores the bare alias
    /// independent of the actual TCP port (equivalent to port 22 token formatting).
    pub fn effective_target<'a>(&'a self, host: &'a str, port: u16) -> (&'a str, u16) {
        if let Some(ref alias) = self.host_key_alias {
            (alias.as_str(), 22)
        } else {
            (host, port)
        }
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

    fn all_read_paths(&self) -> impl Iterator<Item = &Path> {
        self.user_files
            .iter()
            .chain(self.global_files.iter())
            .map(PathBuf::as_path)
    }

    fn load_all_cached(&self) -> Result<Vec<Arc<CachedKnownHostsFile>>, KnownHostsError> {
        let mut files = Vec::new();
        for path in self.all_read_paths() {
            if path.as_os_str().is_empty() {
                continue;
            }
            if let Some(cached) = load_cached_file(path)? {
                files.push(cached);
            }
        }
        Ok(files)
    }

    /// Returns `true` if any configured `known_hosts` file contains a `@cert-authority` entry
    /// matching `(host, port)` (honoring `HostKeyAlias`).
    pub fn has_cert_authority_for(&self, host: &str, port: u16) -> bool {
        let Ok(files) = self.load_all_cached() else {
            return false;
        };
        let (eff_host, eff_port) = self.effective_target(host, port);
        let target = HostMatchTarget::new(eff_host, eff_port);
        files.iter().any(|cached| {
            cached.has_any_cert_authority
                && cached.entries.iter().any(|entry| {
                    entry.marker == Some(Marker::CertAuthority)
                        && entry.matches_target(&target)
                        && entry.decoded_key().is_some()
                })
        })
    }

    /// Async wrapper for [`Self::has_cert_authority_for`] that offloads filesystem I/O onto
    /// Tokio's blocking pool.
    pub async fn has_cert_authority_for_async(&self, host: &str, port: u16) -> bool {
        let store = self.clone();
        let host = host.to_string();
        tokio::task::spawn_blocking(move || store.has_cert_authority_for(&host, port))
            .await
            .unwrap_or(false)
    }

    /// Verifies a server's [`PublicKeyOrCertificate`] against all configured `known_hosts` files
    /// and applies [`Self::strict_checking`] to decide whether to accept, auto-save, prompt,
    /// bypass with warning, or reject.
    ///
    /// `@revoked` entries are unconditionally rejected even when `StrictHostKeyChecking=no`,
    /// matching OpenSSH security semantics.
    pub fn evaluate_server_key_policy(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKeyOrCertificate,
    ) -> Result<HostKeyPolicyOutcome, KnownHostsError> {
        let (eff_host, eff_port) = self.effective_target(host, port);

        let verification = self.verify_server_key(host, port, server_key)?;
        Ok(match verification {
            HostKeyVerification::Trusted => HostKeyPolicyOutcome::Accept,
            HostKeyVerification::Revoked {
                fingerprint,
                key_type,
            } => HostKeyPolicyOutcome::Reject {
                reason: format!(
                    "host key for {eff_host}:{eff_port} ({key_type} {fingerprint}) is marked @revoked in known_hosts"
                ),
            },
            HostKeyVerification::CertificateInvalid {
                reason,
                fingerprint,
                key_type,
            } => match self.strict_checking {
                StrictHostKeyChecking::No => HostKeyPolicyOutcome::BypassWithWarning {
                    fingerprint,
                    key_type,
                },
                StrictHostKeyChecking::Ask
                | StrictHostKeyChecking::Yes
                | StrictHostKeyChecking::AcceptNew => HostKeyPolicyOutcome::Reject {
                    reason: format!(
                        "host certificate for {eff_host}:{eff_port} ({key_type} {fingerprint}) failed verification: {reason}"
                    ),
                },
            },
            HostKeyVerification::Unknown {
                fingerprint,
                key_type,
            } => match self.strict_checking {
                StrictHostKeyChecking::Yes => HostKeyPolicyOutcome::Reject {
                    reason: format!(
                        "StrictHostKeyChecking=yes refused unknown host key for {eff_host}:{eff_port} ({key_type} {fingerprint})"
                    ),
                },
                StrictHostKeyChecking::AcceptNew => HostKeyPolicyOutcome::AcceptAndSaveNew,
                StrictHostKeyChecking::Ask => HostKeyPolicyOutcome::Prompt {
                    host: eff_host.to_string(),
                    port: eff_port,
                    key_type,
                    fingerprint,
                    status: HostKeyStatus::Unknown,
                },
                StrictHostKeyChecking::No => HostKeyPolicyOutcome::BypassWithWarning {
                    fingerprint,
                    key_type,
                },
            },
            HostKeyVerification::Mismatch {
                expected_fingerprint,
                actual_fingerprint,
                key_type,
            } => match self.strict_checking {
                StrictHostKeyChecking::Yes | StrictHostKeyChecking::AcceptNew => {
                    HostKeyPolicyOutcome::Reject {
                        reason: format!(
                            "host key mismatch for {eff_host}:{eff_port} (expected {expected_fingerprint}, got {actual_fingerprint})"
                        ),
                    }
                }
                StrictHostKeyChecking::Ask => HostKeyPolicyOutcome::Prompt {
                    host: eff_host.to_string(),
                    port: eff_port,
                    key_type,
                    fingerprint: actual_fingerprint,
                    status: HostKeyStatus::Mismatch {
                        expected_fingerprint,
                    },
                },
                StrictHostKeyChecking::No => HostKeyPolicyOutcome::BypassWithWarning {
                    fingerprint: actual_fingerprint,
                    key_type,
                },
            },
        })
    }

    /// Async wrapper for [`Self::evaluate_server_key_policy`] running filesystem I/O on Tokio's
    /// blocking pool.
    pub async fn evaluate_server_key_policy_async(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKeyOrCertificate,
    ) -> Result<HostKeyPolicyOutcome, KnownHostsError> {
        let store = self.clone();
        let err_path = self.path().to_path_buf();
        let host = host.to_string();
        let key_cloned = match server_key {
            PublicKeyOrCertificate::PublicKey { key, hash_alg } => {
                PublicKeyOrCertificate::PublicKey {
                    key: key.clone(),
                    hash_alg: *hash_alg,
                }
            }
            PublicKeyOrCertificate::Certificate(cert) => {
                PublicKeyOrCertificate::Certificate(cert.clone())
            }
        };
        tokio::task::spawn_blocking(move || {
            store.evaluate_server_key_policy(&host, port, &key_cloned)
        })
        .await
        .map_err(|err| KnownHostsError::Io {
            path: err_path,
            source: std::io::Error::other(format!("known_hosts policy task failed: {err}")),
        })?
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

    /// Async wrapper for [`Self::verify_server_key`] that offloads filesystem I/O and parsing onto
    /// Tokio's blocking pool.
    pub async fn verify_server_key_async(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKeyOrCertificate,
    ) -> Result<HostKeyVerification, KnownHostsError> {
        let store = self.clone();
        let err_path = self.path().to_path_buf();
        let host = host.to_string();
        match server_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                let key = key.clone();
                tokio::task::spawn_blocking(move || store.verify_public_key(&host, port, &key))
                    .await
                    .map_err(|err| KnownHostsError::Io {
                        path: err_path,
                        source: std::io::Error::other(format!(
                            "known_hosts verify task failed: {err}"
                        )),
                    })?
            }
            PublicKeyOrCertificate::Certificate(cert) => {
                let cert = cert.clone();
                tokio::task::spawn_blocking(move || {
                    store.verify_certificate(&host, port, &cert, None)
                })
                .await
                .map_err(|err| KnownHostsError::Io {
                    path: err_path,
                    source: std::io::Error::other(format!("known_hosts verify task failed: {err}")),
                })?
            }
        }
    }

    /// Verifies a server's OpenSSH host [`Certificate`] against `@revoked` and `@cert-authority`
    /// markers across all configured `known_hosts` files, checking revocation, certificate type
    /// (`Host`), critical options, principal hostname match, CA trust, cryptographic signature,
    /// and validity time window.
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

        let files = self.load_all_cached()?;
        if files.is_empty() {
            return Ok(HostKeyVerification::Unknown {
                fingerprint: host_fp,
                key_type,
            });
        }

        let (eff_host, eff_port) = self.effective_target(host, port);
        let target = HostMatchTarget::new(eff_host, eff_port);
        let mut trusted_cas: Vec<Fingerprint> = Vec::new();
        for cached in &files {
            for entry in &cached.entries {
                if !matches!(entry.marker, Some(Marker::Revoked | Marker::CertAuthority)) {
                    continue;
                }
                if !entry.matches_target(&target) {
                    continue;
                }
                let Some(decoded) = entry.decoded_key() else {
                    continue;
                };
                match entry.marker {
                    Some(Marker::Revoked) => {
                        if decoded.fingerprint_str == host_fp || decoded.fingerprint == ca_fp {
                            return Ok(HostKeyVerification::Revoked {
                                fingerprint: host_fp,
                                key_type,
                            });
                        }
                    }
                    Some(Marker::CertAuthority) => {
                        trusted_cas.push(decoded.fingerprint);
                    }
                    None => {}
                }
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
                .any(|p| p.eq_ignore_ascii_case(eff_host) || glob_match_ci(p, eff_host));
        if !principal_ok {
            return Ok(HostKeyVerification::CertificateInvalid {
                reason: format!(
                    "host certificate principals {principals:?} do not match '{eff_host}'"
                ),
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
        let host_key_type = host_pubkey.algorithm().as_str().to_string();
        Ok(
            match verify_in_files(&files, &target, &host_key_type, &host_fp) {
                KnownHostMatch::Matched => HostKeyVerification::Trusted,
                KnownHostMatch::Revoked => HostKeyVerification::Revoked {
                    fingerprint: host_fp,
                    key_type: host_key_type,
                },
                KnownHostMatch::Unknown => HostKeyVerification::Unknown {
                    fingerprint: host_fp,
                    key_type: host_key_type,
                },
                KnownHostMatch::Mismatch {
                    expected_fingerprint,
                } => HostKeyVerification::Mismatch {
                    expected_fingerprint,
                    actual_fingerprint: host_fp,
                    key_type: host_key_type,
                },
            },
        )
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

    /// Verifies a server host key's SHA-256 fingerprint against all configured `known_hosts` files.
    ///
    /// Always checks `@revoked` entries across ALL files so a revoked key is never trusted even
    /// if a matching entry exists in another file.
    pub fn verify(
        &self,
        host: &str,
        port: u16,
        key_type: &str,
        fingerprint_sha256: &str,
    ) -> Result<KnownHostMatch, KnownHostsError> {
        let files = self.load_all_cached()?;
        if files.is_empty() {
            return Ok(KnownHostMatch::Unknown);
        }
        let (eff_host, eff_port) = self.effective_target(host, port);
        let target = HostMatchTarget::new(eff_host, eff_port);
        Ok(verify_in_files(
            &files,
            &target,
            key_type,
            fingerprint_sha256,
        ))
    }

    /// Trusts and appends a server [`PublicKey`] to the primary writable `UserKnownHostsFile`,
    /// creating parent directories with `0700` permissions on Unix if missing.
    ///
    /// No-op when `UserKnownHostsFile none` (no writable user files configured).
    pub fn trust_and_append(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKey,
    ) -> Result<(), KnownHostsError> {
        let Some(target_path) = self
            .user_files
            .first()
            .filter(|p| !p.as_os_str().is_empty())
        else {
            tracing::debug!(
                host,
                port,
                "UserKnownHostsFile is set to none; skipping host key write"
            );
            return Ok(());
        };
        let clean_key = PublicKey::new(server_key.key_data().clone(), "");
        let openssh = clean_key
            .to_openssh()
            .map_err(|e| KnownHostsError::InvalidKey(e.to_string()))?;
        let (eff_host, eff_port) = self.effective_target(host, port);
        let host_token = Self::format_host_token(eff_host, eff_port);
        append_line_to_file(target_path, &format!("{host_token} {openssh}"))
    }

    /// Async wrapper for [`Self::trust_and_append`] that offloads filesystem I/O onto
    /// Tokio's blocking pool.
    pub async fn trust_and_append_async(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKey,
    ) -> Result<(), KnownHostsError> {
        let store = self.clone();
        let err_path = self.path().to_path_buf();
        let host = host.to_string();
        let key = server_key.clone();
        tokio::task::spawn_blocking(move || store.trust_and_append(&host, port, &key))
            .await
            .map_err(|err| KnownHostsError::Io {
                path: err_path,
                source: std::io::Error::other(format!("known_hosts append task failed: {err}")),
            })?
    }

    /// Replaces any conflicting entries for `(host, port)` in writable user `known_hosts` files
    /// and writes the new trusted [`PublicKey`] to the primary user file (never mutating global files).
    pub fn replace_host_key(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKey,
    ) -> Result<(), KnownHostsError> {
        let Some(primary_path) = self
            .user_files
            .first()
            .filter(|p| !p.as_os_str().is_empty())
        else {
            tracing::debug!(
                host,
                port,
                "UserKnownHostsFile is set to none; skipping host key replace"
            );
            return Ok(());
        };

        let clean_key = PublicKey::new(server_key.key_data().clone(), "");
        let openssh = clean_key
            .to_openssh()
            .map_err(|e| KnownHostsError::InvalidKey(e.to_string()))?;
        let (eff_host, eff_port) = self.effective_target(host, port);
        let host_token = Self::format_host_token(eff_host, eff_port);
        let new_line = format!("{host_token} {openssh}");
        let target = HostMatchTarget::new(eff_host, eff_port);

        // Remove conflicting entries from any secondary user known_hosts files too.
        for secondary in self.user_files.iter().skip(1) {
            if secondary.is_file()
                && let Ok(existing) = std::fs::read_to_string(secondary)
            {
                let mut kept = Vec::new();
                let mut changed = false;
                for raw_line in existing.lines() {
                    if let Some(entry) = parse_cached_line(raw_line)
                        && entry.marker.is_none()
                        && entry.matches_target(&target)
                        && entry.decoded_key().is_some()
                    {
                        changed = true;
                        continue;
                    }
                    kept.push(raw_line.to_string());
                }
                if changed {
                    let mut content = kept.join("\n");
                    if !content.is_empty() {
                        content.push('\n');
                    }
                    pawsh_core::fs::atomic_write_with_mode(
                        secondary,
                        content.as_bytes(),
                        Some(0o600),
                    )
                    .map_err(|source| KnownHostsError::Io {
                        path: secondary.clone(),
                        source,
                    })?;
                    invalidate_known_hosts_cache(secondary);
                }
            }
        }

        ensure_parent_dir(primary_path)?;

        let mut kept_lines: Vec<String> = Vec::new();
        if let Ok(existing) = std::fs::read_to_string(primary_path) {
            for raw_line in existing.lines() {
                if let Some(entry) = parse_cached_line(raw_line)
                    && entry.marker.is_none()
                    && entry.matches_target(&target)
                    && entry.decoded_key().is_some()
                {
                    continue;
                }
                kept_lines.push(raw_line.to_string());
            }
        }
        kept_lines.push(new_line);

        let mut content = kept_lines.join("\n");
        content.push('\n');

        pawsh_core::fs::atomic_write_with_mode(primary_path, content.as_bytes(), Some(0o600))
            .map_err(|source| KnownHostsError::Io {
                path: primary_path.clone(),
                source,
            })?;
        invalidate_known_hosts_cache(primary_path);
        Ok(())
    }

    /// Async wrapper for [`Self::replace_host_key`] that offloads filesystem I/O onto
    /// Tokio's blocking pool.
    pub async fn replace_host_key_async(
        &self,
        host: &str,
        port: u16,
        server_key: &PublicKey,
    ) -> Result<(), KnownHostsError> {
        let store = self.clone();
        let err_path = self.path().to_path_buf();
        let host = host.to_string();
        let key = server_key.clone();
        tokio::task::spawn_blocking(move || store.replace_host_key(&host, port, &key))
            .await
            .map_err(|err| KnownHostsError::Io {
                path: err_path,
                source: std::io::Error::other(format!("known_hosts replace task failed: {err}")),
            })?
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
}

fn load_cached_file(path: &Path) -> Result<Option<Arc<CachedKnownHostsFile>>, KnownHostsError> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            invalidate_known_hosts_cache(path);
            return Ok(None);
        }
        Err(source) => {
            return Err(KnownHostsError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };

    let stamp = FileStamp {
        mtime: meta.modified().ok(),
        len: meta.len(),
    };

    {
        let cache = known_hosts_cache().lock();
        if let Some(cached) = cache.get(path)
            && cached.stamp == stamp
        {
            return Ok(Some(Arc::clone(cached)));
        }
    }

    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            invalidate_known_hosts_cache(path);
            return Ok(None);
        }
        Err(source) => {
            return Err(KnownHostsError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };

    let opened_meta = file.metadata().map_err(|source| KnownHostsError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let opened_stamp = FileStamp {
        mtime: opened_meta.modified().ok(),
        len: opened_meta.len(),
    };

    let mut contents = String::with_capacity(
        usize::try_from(opened_stamp.len)
            .unwrap_or(0)
            .min(1024 * 1024),
    );
    file.read_to_string(&mut contents)
        .map_err(|source| KnownHostsError::Io {
            path: path.to_path_buf(),
            source,
        })?;

    #[cfg(test)]
    TEST_CACHE_MISSES.with(|c| c.set(c.get() + 1));

    let mut entries = Vec::new();
    let mut has_any_cert_authority = false;
    for raw_line in contents.lines() {
        if let Some(entry) = parse_cached_line(raw_line) {
            if entry.marker == Some(Marker::CertAuthority) {
                has_any_cert_authority = true;
            }
            entries.push(entry);
        }
    }

    let parsed = Arc::new(CachedKnownHostsFile {
        stamp: opened_stamp,
        entries,
        has_any_cert_authority,
    });

    let mut cache = known_hosts_cache().lock();
    if cache.len() >= MAX_CACHED_KNOWN_HOSTS_FILES && !cache.contains_key(path) {
        cache.clear();
    }
    cache.insert(path.to_path_buf(), Arc::clone(&parsed));

    Ok(Some(parsed))
}

fn ensure_parent_dir(path: &Path) -> Result<(), KnownHostsError> {
    if let Some(parent) = path.parent()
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

fn append_line_to_file(path: &Path, line: &str) -> Result<(), KnownHostsError> {
    ensure_parent_dir(path)?;

    let mut opts = OpenOptions::new();
    opts.read(true).append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts.open(path).map_err(|source| KnownHostsError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    let mut needs_leading_newline = false;
    let len = file
        .metadata()
        .map_err(|source| KnownHostsError::Io {
            path: path.to_path_buf(),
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
            path: path.to_path_buf(),
            source,
        })?;

    if needs_leading_newline {
        file.write_all(b"\n")
            .map_err(|source| KnownHostsError::Io {
                path: path.to_path_buf(),
                source,
            })?;
    }
    file.write_all(line.as_bytes())
        .and_then(|()| file.write_all(b"\n"))
        .and_then(|()| file.flush())
        .map_err(|source| KnownHostsError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    invalidate_known_hosts_cache(path);
    Ok(())
}

fn verify_in_files(
    files: &[Arc<CachedKnownHostsFile>],
    target: &HostMatchTarget,
    key_type: &str,
    fingerprint_sha256: &str,
) -> KnownHostMatch {
    let mut matched_trusted = false;
    let mut same_alg_expected: Option<String> = None;
    let mut any_alg_expected: Option<String> = None;

    for cached in files {
        for entry in &cached.entries {
            if entry.marker == Some(Marker::CertAuthority) {
                continue;
            }
            if !entry.matches_target(target) {
                continue;
            }

            let Some(decoded) = entry.decoded_key() else {
                continue;
            };
            let stored_fp = decoded.fingerprint_str.as_str();
            let stored_alg = decoded.algorithm.as_str();

            if entry.marker == Some(Marker::Revoked) {
                if stored_fp == fingerprint_sha256
                    && (key_type.is_empty() || stored_alg == key_type)
                {
                    return KnownHostMatch::Revoked;
                }
                continue;
            }

            if stored_fp == fingerprint_sha256 && (key_type.is_empty() || stored_alg == key_type) {
                matched_trusted = true;
            } else {
                if stored_alg == key_type && same_alg_expected.is_none() {
                    same_alg_expected = Some(decoded.fingerprint_str.clone());
                }
                if any_alg_expected.is_none() {
                    any_alg_expected = Some(decoded.fingerprint_str.clone());
                }
            }
        }
    }

    if matched_trusted {
        KnownHostMatch::Matched
    } else if let Some(expected_fingerprint) = same_alg_expected.or(any_alg_expected) {
        KnownHostMatch::Mismatch {
            expected_fingerprint,
        }
    } else {
        KnownHostMatch::Unknown
    }
}

fn split_first_ws_token(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    if s.is_empty() {
        return None;
    }
    match s.find(char::is_whitespace) {
        Some(idx) => Some((&s[..idx], &s[idx..])),
        None => Some((s, "")),
    }
}

/// Parses only the marker and host pattern field of a `known_hosts` line, deferring base64
/// public-key decoding until the host pattern actually matches a queried `(host, port)`.
fn parse_cached_line(raw_line: &str) -> Option<CachedKnownHostEntry> {
    let trimmed = raw_line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }

    let (first, rest) = split_first_ws_token(trimmed)?;
    let (marker, hosts_str, key_rest) = if first.starts_with('@') {
        let marker = match Marker::from_str(first) {
            Ok(m) => m,
            Err(err) => {
                tracing::debug!(?err, "skipping unsupported known_hosts marker");
                return None;
            }
        };
        let (hosts, after_hosts) = split_first_ws_token(rest)?;
        (Some(marker), hosts, after_hosts)
    } else {
        (None, first, rest)
    };

    let raw_key_tail = key_rest.trim_start();
    if raw_key_tail.is_empty() {
        return None;
    }

    let host_patterns = match HostPatterns::from_str(hosts_str) {
        Ok(hp) => hp,
        Err(err) => {
            tracing::debug!(?err, "skipping malformed known_hosts host pattern");
            return None;
        }
    };

    Some(CachedKnownHostEntry {
        marker,
        host_patterns,
        raw_key_tail: raw_key_tail.to_string(),
        decoded_key: OnceLock::new(),
    })
}

fn decode_key_tail(raw_key_tail: &str) -> Option<DecodedKeyInfo> {
    #[cfg(test)]
    TEST_KEY_DECODES.with(|c| c.set(c.get() + 1));

    let parsed = PublicKey::from_openssh(raw_key_tail).or_else(|_| {
        let normalized = raw_key_tail
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        PublicKey::from_openssh(&normalized)
    });
    match parsed {
        Ok(key) => {
            let fingerprint = key.fingerprint(HashAlg::Sha256);
            let fingerprint_str = fingerprint.to_string();
            let algorithm = key.algorithm().as_str().to_string();
            Some(DecodedKeyInfo {
                algorithm,
                fingerprint_str,
                fingerprint,
            })
        }
        Err(err) => {
            tracing::debug!(?err, "skipping unsupported or malformed known_hosts key");
            None
        }
    }
}

fn host_patterns_match_target(patterns: &HostPatterns, target: &HostMatchTarget) -> bool {
    match patterns {
        HostPatterns::Patterns(list) => match_plain_patterns(list, target),
        HostPatterns::HashedName { salt, hash } => {
            if hmac_sha1(salt, target.canonical.as_bytes()) == *hash {
                return true;
            }
            target
                .canonical_lower
                .as_deref()
                .is_some_and(|lower| hmac_sha1(salt, lower.as_bytes()) == *hash)
        }
    }
}

fn match_plain_patterns(patterns: &[String], target: &HostMatchTarget) -> bool {
    let matches_target = |pat: &str| -> bool {
        if glob_match_ci(pat, &target.canonical) {
            return true;
        }
        if let Some(ref b22) = target.bracketed_22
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
pub(crate) fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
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
mod tests;
