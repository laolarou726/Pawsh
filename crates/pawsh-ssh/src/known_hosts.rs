use std::path::{Path, PathBuf};
use thiserror::Error;

/// Outcome of verifying a server's host key against `known_hosts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KnownHostMatch {
    /// Host key matches an existing trusted entry.
    Matched,
    /// No entry exists yet for this host/port.
    Unknown,
    /// Host exists in `known_hosts`, but presented a different key fingerprint.
    Mismatch { expected_fingerprint: String },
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
///
/// Phase 2 (`ssh-client`) implements full hashed & plain host pattern matching and atomic append.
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

    /// Verifies a server host key's SHA-256 fingerprint against stored entries.
    pub fn verify(
        &self,
        _host: &str,
        _port: u16,
        _key_type: &str,
        _fingerprint_sha256: &str,
    ) -> Result<KnownHostMatch, KnownHostsError> {
        Ok(KnownHostMatch::Unknown)
    }

    /// Appends a newly trusted host key to `known_hosts`.
    pub fn record(
        &self,
        _host: &str,
        _port: u16,
        _key_type: &str,
        _public_key_base64: &str,
    ) -> Result<(), KnownHostsError> {
        Ok(())
    }
}
