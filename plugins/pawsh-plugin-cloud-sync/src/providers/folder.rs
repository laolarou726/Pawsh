//! Local / cloud-synced folder provider (OneDrive, iCloud Drive, Dropbox, Google Drive,
//! Syncthing, or mounted NAS directories) using atomic temp-write-and-rename.

use super::{RemoteFetchResult, RemotePutResult, SyncError, SyncProvider};
use crate::crypto::write_private_file_atomic;
use async_trait::async_trait;
use ring::digest::{SHA256, digest};
use std::path::PathBuf;

/// Stores encrypted Pawsh envelopes inside any user-chosen local or cloud-synced folder.
pub struct LocalFolderProvider {
    dir: PathBuf,
    relative_segments: Vec<String>,
}

impl LocalFolderProvider {
    pub fn new(folder_path: &str, filename: &str) -> Result<Self, SyncError> {
        let dir_trimmed = folder_path.trim();
        if dir_trimmed.is_empty() {
            return Err(SyncError::InvalidConfig(
                "sync folder path must not be empty".to_string(),
            ));
        }
        let file_trimmed = filename.trim();
        if file_trimmed.is_empty()
            || file_trimmed.starts_with('/')
            || file_trimmed.starts_with('\\')
            || file_trimmed.contains('\\')
            || file_trimmed.contains(':')
            || file_trimmed.chars().any(char::is_control)
        {
            return Err(SyncError::InvalidConfig(
                "invalid sync filename".to_string(),
            ));
        }
        let segments: Vec<String> = file_trimmed.split('/').map(ToOwned::to_owned).collect();
        if segments.is_empty()
            || segments
                .iter()
                .any(|s| s.is_empty() || s == "." || s == ".." || s.contains(".."))
        {
            return Err(SyncError::InvalidConfig(
                "invalid sync filename".to_string(),
            ));
        }
        Ok(Self {
            dir: PathBuf::from(dir_trimmed),
            relative_segments: segments,
        })
    }

    fn target_path(&self) -> PathBuf {
        let mut path = self.dir.clone();
        for seg in &self.relative_segments {
            path.push(seg);
        }
        path
    }
}

#[async_trait]
impl SyncProvider for LocalFolderProvider {
    async fn test_connection(&self) -> Result<String, SyncError> {
        let dir = self.dir.clone();
        tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&dir).map_err(|e| SyncError::Io(e.to_string()))?;
            let probe = dir.join(format!(".pawsh-sync-probe-{}", uuid::Uuid::new_v4()));
            std::fs::write(&probe, b"ok").map_err(|e| SyncError::Io(e.to_string()))?;
            let _ = std::fs::remove_file(&probe);
            Ok(format!("Folder writable: {}", dir.display()))
        })
        .await
        .map_err(|e| SyncError::Io(e.to_string()))?
    }

    async fn fetch_envelope(&self) -> Result<Option<RemoteFetchResult>, SyncError> {
        let path = self.target_path();
        tokio::task::spawn_blocking(move || {
            if !path.exists() {
                return Ok(None);
            }
            let bytes = std::fs::read(&path).map_err(|e| SyncError::Io(e.to_string()))?;
            let etag = hex::encode(digest(&SHA256, &bytes).as_ref());
            Ok(Some(RemoteFetchResult {
                envelope_json: bytes,
                etag: Some(etag),
            }))
        })
        .await
        .map_err(|e| SyncError::Io(e.to_string()))?
    }

    async fn put_envelope(&self, envelope_json: &[u8]) -> Result<RemotePutResult, SyncError> {
        let path = self.target_path();
        let data = envelope_json.to_vec();
        tokio::task::spawn_blocking(move || {
            write_private_file_atomic(&path, &data).map_err(|e| SyncError::Io(e.to_string()))?;
            let etag = hex::encode(digest(&SHA256, &data).as_ref());
            Ok(RemotePutResult {
                etag: Some(etag),
                created_gist_id: None,
            })
        })
        .await
        .map_err(|e| SyncError::Io(e.to_string()))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_folder_provider_atomically_writes_and_reads_envelope() {
        let dir = std::env::temp_dir().join(format!("pawsh-sync-folder-{}", uuid::Uuid::new_v4()));
        let provider =
            LocalFolderProvider::new(&dir.to_string_lossy(), "pawsh-sync-v1.json").unwrap();

        assert!(provider.test_connection().await.is_ok());
        assert!(provider.fetch_envelope().await.unwrap().is_none());

        let put = provider.put_envelope(br#"{"folder":"ok"}"#).await.unwrap();
        assert!(put.etag.is_some());

        let fetched = provider.fetch_envelope().await.unwrap().expect("envelope");
        assert_eq!(fetched.envelope_json, br#"{"folder":"ok"}"#);
        assert_eq!(fetched.etag, put.etag);

        // Ensure no leftover temp files remain.
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["pawsh-sync-v1.json".to_string()]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
