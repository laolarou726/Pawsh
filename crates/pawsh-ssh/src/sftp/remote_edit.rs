//! Secure local temp-file fetch, hash/permission tracking, and atomic upload helper for remote
//! file editing over SFTP.

use crate::sftp::protocol::FileAttributes;
use crate::sftp::{SftpClient, SftpError, TransferCancelToken, join_remote_path};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Default hard cap on remote files fetched for interactive editing (32 MiB).
pub const DEFAULT_REMOTE_EDIT_MAX_BYTES: usize = 32 * 1024 * 1024;

static NEXT_EDIT_SEQ: AtomicU64 = AtomicU64::new(1);

/// Result of attempting to sync local edits back to the remote SFTP server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteEditUploadOutcome {
    /// Local file content matched the last synced SHA-256 hash; nothing was uploaded.
    Unchanged,
    /// Modified contents were safely written back to the remote path.
    Uploaded {
        bytes_written: u64,
        sha256_hex: String,
    },
    /// Remote file modification timestamp changed since fetch; upload was aborted to avoid clobbering.
    RemoteModifiedConflict {
        expected_mtime: Option<u64>,
        current_mtime: Option<u64>,
    },
}

/// Tracks a remote file checked out into a private local temporary file for external/in-app editing.
#[derive(Debug)]
pub struct RemoteFileEditSession {
    remote_path: String,
    local_dir: PathBuf,
    local_path: PathBuf,
    original_permissions: u32,
    original_mtime: Option<u64>,
    original_sha256: [u8; 32],
    last_uploaded_sha256: [u8; 32],
    auto_cleanup: bool,
}

impl RemoteFileEditSession {
    /// Fetches `remote_path` into a newly created private temp file (mode `0o700` dir / `0o600`
    /// file on Unix), preserving the original filename extension and recording remote permissions,
    /// mtime, and SHA-256 content hash.
    pub async fn fetch(
        client: &SftpClient,
        remote_path: &str,
        temp_root: Option<&Path>,
        max_bytes: usize,
        cancel: &TransferCancelToken,
    ) -> Result<Self, SftpError> {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let meta = client.stat(remote_path).await?;
        if meta.is_dir() {
            return Err(SftpError::Protocol(format!(
                "cannot edit remote directory '{remote_path}'"
            )));
        }
        if meta.size > max_bytes as u64 {
            return Err(SftpError::Protocol(format!(
                "remote file '{remote_path}' ({} bytes) exceeds edit limit ({max_bytes} bytes)",
                meta.size
            )));
        }

        let bytes = client.read_file_bytes(remote_path, max_bytes).await?;
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let sha256 = compute_sha256(&bytes);
        let safe_name = sanitize_local_edit_filename(remote_path);
        let base_root = temp_root.map_or_else(std::env::temp_dir, Path::to_path_buf);
        let seq = NEXT_EDIT_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let local_dir = base_root.join(format!(
            "pawsh-remote-edit-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let local_path = local_dir.join(&safe_name);

        let dir_clone = local_dir.clone();
        let path_clone = local_path.clone();
        tokio::task::spawn_blocking(move || {
            create_private_temp_file(&dir_clone, &path_clone, &bytes)
        })
        .await
        .map_err(|err| SftpError::Protocol(format!("temp file staging task failed: {err}")))??;

        let original_permissions = if meta.permissions == 0 {
            0o644
        } else {
            meta.permissions & 0o7777
        };

        Ok(Self {
            remote_path: remote_path.to_string(),
            local_dir,
            local_path,
            original_permissions,
            original_mtime: meta.mtime,
            original_sha256: sha256,
            last_uploaded_sha256: sha256,
            auto_cleanup: true,
        })
    }

    /// Configures whether dropping this session removes the temporary file and session folder.
    pub fn with_auto_cleanup(mut self, enabled: bool) -> Self {
        self.auto_cleanup = enabled;
        self
    }

    pub fn remote_path(&self) -> &str {
        &self.remote_path
    }

    pub fn local_path(&self) -> &Path {
        &self.local_path
    }

    pub fn original_permissions(&self) -> u32 {
        self.original_permissions
    }

    pub fn original_mtime(&self) -> Option<u64> {
        self.original_mtime
    }

    pub fn original_sha256_hex(&self) -> String {
        encode_hex(&self.original_sha256)
    }

    pub fn last_uploaded_sha256_hex(&self) -> String {
        encode_hex(&self.last_uploaded_sha256)
    }

    /// Computes the current SHA-256 digest of the local temporary file as lowercase hex.
    pub fn local_sha256_hex(&self) -> Result<String, SftpError> {
        let data = std::fs::read(&self.local_path)?;
        Ok(encode_hex(&compute_sha256(&data)))
    }

    /// Returns `true` if the local temp file contents differ from the last synced hash.
    pub fn has_local_changes(&self) -> Result<bool, SftpError> {
        let data = std::fs::read(&self.local_path)?;
        Ok(compute_sha256(&data) != self.last_uploaded_sha256)
    }

    /// Async non-blocking variant of [`Self::has_local_changes`] backed by `tokio::fs::read`.
    pub async fn has_local_changes_async(&self) -> Result<bool, SftpError> {
        let data = tokio::fs::read(&self.local_path).await?;
        Ok(compute_sha256(&data) != self.last_uploaded_sha256)
    }

    /// Uploads modified local file contents back to the remote path atomically (via a sibling
    /// staging file + `posix-rename@openssh.com` when supported, falling back safely to in-place
    /// write while preserving original permissions).
    pub async fn upload_if_modified(
        &mut self,
        client: &SftpClient,
        check_remote_conflict: bool,
        cancel: &TransferCancelToken,
    ) -> Result<RemoteEditUploadOutcome, SftpError> {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let bytes = tokio::fs::read(&self.local_path).await?;
        let new_hash = compute_sha256(&bytes);
        if new_hash == self.last_uploaded_sha256 {
            return Ok(RemoteEditUploadOutcome::Unchanged);
        }

        if check_remote_conflict
            && let Ok(current_meta) = client.stat(&self.remote_path).await
            && current_meta.mtime != self.original_mtime
        {
            return Ok(RemoteEditUploadOutcome::RemoteModifiedConflict {
                expected_mtime: self.original_mtime,
                current_mtime: current_meta.mtime,
            });
        }

        let staging_path = sibling_remote_staging_path(&self.remote_path);
        let staging_attrs = FileAttributes::with_permissions(self.original_permissions);
        let atomic_ok = match client
            .write_file_bytes_with_attrs(&staging_path, &bytes, staging_attrs)
            .await
        {
            Ok(()) => {
                if let Err(err) = client.rename(&staging_path, &self.remote_path).await {
                    tracing::debug!(
                        %err,
                        remote = %self.remote_path,
                        "atomic staging rename failed during remote edit; falling back to direct write"
                    );
                    let _ = client.remove_file(&staging_path).await;
                    false
                } else {
                    true
                }
            }
            Err(err) => {
                tracing::debug!(
                    %err,
                    remote = %self.remote_path,
                    "staging file creation failed during remote edit; falling back to direct write"
                );
                let _ = client.remove_file(&staging_path).await;
                false
            }
        };

        if !atomic_ok {
            if cancel.is_cancelled() {
                return Err(SftpError::Cancelled);
            }
            client.write_file_bytes(&self.remote_path, &bytes).await?;
        }

        // Best-effort restore of original POSIX permission bits.
        let _ = client
            .set_permissions(&self.remote_path, self.original_permissions)
            .await;

        if let Ok(updated_meta) = client.stat(&self.remote_path).await {
            self.original_mtime = updated_meta.mtime;
        }
        self.last_uploaded_sha256 = new_hash;

        Ok(RemoteEditUploadOutcome::Uploaded {
            bytes_written: bytes.len() as u64,
            sha256_hex: encode_hex(&new_hash),
        })
    }

    /// Explicitly removes the local temp file and its private staging directory.
    pub fn cleanup(&self) -> Result<(), SftpError> {
        if self.local_path.exists() {
            std::fs::remove_file(&self.local_path)?;
        }
        if self.local_dir.exists() {
            let _ = std::fs::remove_dir(&self.local_dir);
        }
        Ok(())
    }
}

impl Drop for RemoteFileEditSession {
    fn drop(&mut self) {
        if self.auto_cleanup {
            let _ = self.cleanup();
        }
    }
}

fn create_private_temp_file(dir: &Path, path: &Path, bytes: &[u8]) -> Result<(), SftpError> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let write_res: std::io::Result<()> = (|| {
        let mut file = opts.open(path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_dir(dir);
        return Err(SftpError::Io(err));
    }
    Ok(())
}

fn sanitize_local_edit_filename(remote_path: &str) -> String {
    let raw = remote_path
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("remote_file");
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
                )
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "remote_file".to_string()
    } else {
        cleaned
    }
}

fn sibling_remote_staging_path(remote_path: &str) -> String {
    let seq = NEXT_EDIT_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let (parent, name) = match remote_path.rsplit_once('/') {
        Some(("", n)) => ("/", n),
        Some((p, n)) => (p, n),
        None => (".", remote_path),
    };
    let tmp_name = format!(".{name}.pawsh-edit-{pid}-{seq}.tmp");
    if parent == "." {
        tmp_name
    } else {
        join_remote_path(parent, &tmp_name)
    }
}

pub(crate) fn compute_sha256(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_edit_filename_and_builds_sibling_staging_path() {
        assert_eq!(
            sanitize_local_edit_filename("/etc/nginx/nginx.conf"),
            "nginx.conf"
        );
        assert_eq!(
            sanitize_local_edit_filename("/tmp/bad:name?.txt"),
            "bad_name_.txt"
        );
        assert_eq!(sanitize_local_edit_filename(".."), "remote_file");

        let st = sibling_remote_staging_path("/etc/nginx/nginx.conf");
        assert!(st.starts_with("/etc/nginx/.nginx.conf.pawsh-edit-"));
        assert!(
            Path::new(&st)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
        );

        let root_st = sibling_remote_staging_path("/hosts");
        assert!(root_st.starts_with("/.hosts.pawsh-edit-"));
    }

    #[test]
    fn sha256_matches_nist_vector() {
        assert_eq!(
            encode_hex(&compute_sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
