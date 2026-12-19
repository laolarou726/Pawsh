use pawsh_core::SshProfile;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Errors returned while reading or parsing `~/.ssh/config`.
#[derive(Debug, Error)]
pub enum SshConfigError {
    #[error("I/O error reading SSH config at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Parses OpenSSH client config files (`~/.ssh/config`) into Pawsh [`SshProfile`] entries.
///
/// Phase 2 (`ssh-client`) implements full `Host` / `Match` / `Include` / `HostName` /
/// `User` / `Port` / `IdentityFile` / `ProxyJump` / `ForwardAgent` resolution.
pub struct SshConfigLoader;

impl SshConfigLoader {
    /// Returns the default user `~/.ssh/config` path if a home directory is available.
    pub fn default_path() -> Option<PathBuf> {
        dirs::home_dir().map(|h| h.join(".ssh").join("config"))
    }

    /// Loads profiles from `~/.ssh/config`, returning an empty list if the file does not exist.
    pub fn load_default() -> Result<Vec<SshProfile>, SshConfigError> {
        match Self::default_path() {
            Some(path) if path.exists() => Self::load_from_path(&path),
            _ => Ok(Vec::new()),
        }
    }

    /// Loads profiles from an explicit OpenSSH config file path.
    pub fn load_from_path(path: &Path) -> Result<Vec<SshProfile>, SshConfigError> {
        let contents = std::fs::read_to_string(path).map_err(|source| SshConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(Self::parse_str(&contents))
    }

    /// Parses raw OpenSSH config text into [`SshProfile`] records.
    pub fn parse_str(contents: &str) -> Vec<SshProfile> {
        let _ = contents;
        Vec::new()
    }
}
