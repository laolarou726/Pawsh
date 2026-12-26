//! Transfer conflict resolution policy and non-colliding rename path generation for SFTP transfers.

use crate::sftp::{SftpClient, SftpError, SftpMetadata};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Maximum rename suffix attempts before falling back to a unique timestamped suffix.
const MAX_RENAME_ATTEMPTS: usize = 1_000;

/// Policy controlling how SFTP uploads and downloads handle an existing destination file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferConflictPolicy {
    /// Replace the existing destination file unconditionally.
    #[default]
    Overwrite,
    /// Leave the existing destination file untouched and skip the transfer.
    Skip,
    /// Transfer to a newly generated non-colliding sibling filename (e.g. `report (1).txt`).
    Rename,
    /// Overwrite only when the source modification timestamp is strictly newer than the existing target.
    OverwriteIfNewer,
    /// Pause and require an interactive user decision before writing to the destination.
    Ask,
}

/// Comparable file metadata used to evaluate transfer conflicts across local and remote filesystems.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictTargetInfo {
    pub size: u64,
    /// Unix epoch timestamp in seconds, if known.
    pub mtime: Option<u64>,
}

impl ConflictTargetInfo {
    pub const fn new(size: u64, mtime: Option<u64>) -> Self {
        Self { size, mtime }
    }

    pub fn from_sftp_metadata(meta: &SftpMetadata) -> Self {
        Self {
            size: meta.size,
            mtime: meta.mtime,
        }
    }

    pub fn from_local_metadata(meta: &std::fs::Metadata) -> Self {
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        Self {
            size: meta.len(),
            mtime,
        }
    }
}

impl From<&SftpMetadata> for ConflictTargetInfo {
    fn from(meta: &SftpMetadata) -> Self {
        Self::from_sftp_metadata(meta)
    }
}

/// Resolution produced by evaluating a [`TransferConflictPolicy`] against source and existing target metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConflictDecision {
    /// Proceed with transferring directly to the original destination path.
    Proceed,
    /// Skip this transfer without modifying the existing destination file.
    Skip,
    /// Proceed using the supplied non-colliding destination path.
    RenameTo(String),
    /// Caller must prompt the user with source and existing target metadata.
    PromptRequired {
        source: ConflictTargetInfo,
        existing: ConflictTargetInfo,
    },
}

/// Evaluates `policy` against optional `existing` target metadata and generates a safe renamed
/// path via `path_exists` when `TransferConflictPolicy::Rename` applies.
pub fn evaluate_conflict<F>(
    policy: TransferConflictPolicy,
    source: ConflictTargetInfo,
    existing: Option<ConflictTargetInfo>,
    target_path: &str,
    path_exists: F,
) -> ConflictDecision
where
    F: FnMut(&str) -> bool,
{
    let Some(existing_info) = existing else {
        return ConflictDecision::Proceed;
    };

    match policy {
        TransferConflictPolicy::Overwrite => ConflictDecision::Proceed,
        TransferConflictPolicy::Skip => ConflictDecision::Skip,
        TransferConflictPolicy::Rename => {
            ConflictDecision::RenameTo(generate_non_colliding_path(target_path, path_exists))
        }
        TransferConflictPolicy::OverwriteIfNewer => match (source.mtime, existing_info.mtime) {
            (Some(src_mtime), Some(dst_mtime)) if src_mtime > dst_mtime => {
                ConflictDecision::Proceed
            }
            (Some(_), None) => ConflictDecision::Proceed,
            _ => ConflictDecision::Skip,
        },
        TransferConflictPolicy::Ask => ConflictDecision::PromptRequired {
            source,
            existing: existing_info,
        },
    }
}

/// Generates a non-colliding sibling path for `base_path` by probing `exists` with increasing
/// numeric suffixes (`name (1).ext`, `name (2).ext`, ...).
pub fn generate_non_colliding_path<F>(base_path: &str, mut exists: F) -> String
where
    F: FnMut(&str) -> bool,
{
    for idx in 1..=MAX_RENAME_ATTEMPTS {
        let candidate = generate_renamed_candidate(base_path, idx);
        if !exists(&candidate) {
            return candidate;
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let (dir, stem, ext) = split_path_components(base_path);
    format!("{dir}{stem} ({nanos}){ext}")
}

/// Formats the `index`-th renamed sibling candidate for `base_path` while preserving directory
/// prefix, dotfiles, and common multi-part archive extensions (`.tar.gz`, `.tar.bz2`, `.tar.xz`,
/// `.tar.zst`).
pub fn generate_renamed_candidate(base_path: &str, index: usize) -> String {
    let (dir, stem, ext) = split_path_components(base_path);
    format!("{dir}{stem} ({index}){ext}")
}

/// Resolves an upload conflict against a remote SFTP path using `client.stat(...)`.
pub async fn resolve_remote_conflict(
    client: &SftpClient,
    policy: TransferConflictPolicy,
    source: ConflictTargetInfo,
    remote_path: &str,
) -> Result<ConflictDecision, SftpError> {
    let existing = match client.stat(remote_path).await {
        Ok(meta) => Some(ConflictTargetInfo::from_sftp_metadata(&meta)),
        Err(err) if err.is_not_found() => None,
        Err(err) => return Err(err),
    };

    let Some(existing_info) = existing else {
        return Ok(ConflictDecision::Proceed);
    };

    if policy != TransferConflictPolicy::Rename {
        return Ok(evaluate_conflict(
            policy,
            source,
            Some(existing_info),
            remote_path,
            |_| false,
        ));
    }

    for idx in 1..=MAX_RENAME_ATTEMPTS {
        let candidate = generate_renamed_candidate(remote_path, idx);
        match client.stat(&candidate).await {
            Ok(_) => {}
            Err(err) if err.is_not_found() => return Ok(ConflictDecision::RenameTo(candidate)),
            Err(err) => return Err(err),
        }
    }

    let nanos = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let (dir, stem, ext) = split_path_components(remote_path);
    Ok(ConflictDecision::RenameTo(format!(
        "{dir}{stem} ({nanos}){ext}"
    )))
}

/// Resolves a download conflict against a local filesystem destination path.
pub fn resolve_local_conflict(
    policy: TransferConflictPolicy,
    source: ConflictTargetInfo,
    local_path: &Path,
) -> Result<ConflictDecision, SftpError> {
    let existing = match std::fs::metadata(local_path) {
        Ok(meta) => Some(ConflictTargetInfo::from_local_metadata(&meta)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(SftpError::Io(err)),
    };
    let target_str = local_path.to_string_lossy();
    Ok(evaluate_conflict(
        policy,
        source,
        existing,
        &target_str,
        |candidate| Path::new(candidate).exists(),
    ))
}

/// Async non-blocking variant of [`resolve_local_conflict`] using `tokio::fs` so async SFTP
/// download tasks never perform blocking filesystem metadata checks on Tokio worker threads.
pub async fn resolve_local_conflict_async(
    policy: TransferConflictPolicy,
    source: ConflictTargetInfo,
    local_path: &Path,
) -> Result<ConflictDecision, SftpError> {
    let existing = match tokio::fs::metadata(local_path).await {
        Ok(meta) => Some(ConflictTargetInfo::from_local_metadata(&meta)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(err) => return Err(SftpError::Io(err)),
    };
    let Some(existing_info) = existing else {
        return Ok(ConflictDecision::Proceed);
    };

    let target_str = local_path.to_string_lossy();
    if policy != TransferConflictPolicy::Rename {
        return Ok(evaluate_conflict(
            policy,
            source,
            Some(existing_info),
            &target_str,
            |_| false,
        ));
    }

    for idx in 1..=MAX_RENAME_ATTEMPTS {
        let candidate = generate_renamed_candidate(&target_str, idx);
        match tokio::fs::try_exists(Path::new(&candidate)).await {
            Ok(false) => return Ok(ConflictDecision::RenameTo(candidate)),
            Ok(true) => {}
            Err(err) => return Err(SftpError::Io(err)),
        }
    }

    let nanos = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let (dir, stem, ext) = split_path_components(&target_str);
    Ok(ConflictDecision::RenameTo(format!(
        "{dir}{stem} ({nanos}){ext}"
    )))
}

fn split_path_components(path: &str) -> (&str, &str, &str) {
    const COMPOUND_EXTS: [&str; 5] = [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tar.lz4"];

    let sep_idx = path.rfind(['/', '\\']).map_or(0, |idx| idx + 1);
    let (dir, filename) = path.split_at(sep_idx);

    if filename.is_empty() {
        return (dir, "", "");
    }

    let lower = filename.to_ascii_lowercase();
    for compound in COMPOUND_EXTS {
        if lower.ends_with(compound) && filename.len() > compound.len() {
            let split = filename.len() - compound.len();
            let stem = &filename[..split];
            if !stem.is_empty() && stem != "." {
                return (dir, stem, &filename[split..]);
            }
        }
    }

    // Preserve dotfiles without a second dot (e.g. `.bashrc` -> stem `.bashrc`, ext ``).
    if let Some(dot_idx) = filename.rfind('.')
        && dot_idx > 0
        && dot_idx + 1 < filename.len()
    {
        return (dir, &filename[..dot_idx], &filename[dot_idx..]);
    }

    (dir, filename, "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn evaluate_conflict_covers_all_policies() {
        let src_newer = ConflictTargetInfo::new(200, Some(2_000));
        let src_older = ConflictTargetInfo::new(150, Some(1_000));
        let existing = ConflictTargetInfo::new(100, Some(1_500));

        // No existing destination always proceeds regardless of policy.
        for policy in [
            TransferConflictPolicy::Overwrite,
            TransferConflictPolicy::Skip,
            TransferConflictPolicy::Rename,
            TransferConflictPolicy::OverwriteIfNewer,
            TransferConflictPolicy::Ask,
        ] {
            assert_eq!(
                evaluate_conflict(policy, src_newer, None, "/srv/app.log", |_| false),
                ConflictDecision::Proceed
            );
        }

        assert_eq!(
            evaluate_conflict(
                TransferConflictPolicy::Overwrite,
                src_older,
                Some(existing),
                "/srv/app.log",
                |_| true
            ),
            ConflictDecision::Proceed
        );
        assert_eq!(
            evaluate_conflict(
                TransferConflictPolicy::Skip,
                src_newer,
                Some(existing),
                "/srv/app.log",
                |_| true
            ),
            ConflictDecision::Skip
        );
        assert_eq!(
            evaluate_conflict(
                TransferConflictPolicy::OverwriteIfNewer,
                src_newer,
                Some(existing),
                "/srv/app.log",
                |_| true
            ),
            ConflictDecision::Proceed
        );
        assert_eq!(
            evaluate_conflict(
                TransferConflictPolicy::OverwriteIfNewer,
                src_older,
                Some(existing),
                "/srv/app.log",
                |_| true
            ),
            ConflictDecision::Skip
        );
        assert_eq!(
            evaluate_conflict(
                TransferConflictPolicy::OverwriteIfNewer,
                existing,
                Some(existing),
                "/srv/app.log",
                |_| true
            ),
            ConflictDecision::Skip
        );
        assert_eq!(
            evaluate_conflict(
                TransferConflictPolicy::Ask,
                src_newer,
                Some(existing),
                "/srv/app.log",
                |_| true
            ),
            ConflictDecision::PromptRequired {
                source: src_newer,
                existing,
            }
        );

        let taken: HashSet<&str> = ["/srv/app.log", "/srv/app (1).log", "/srv/app (2).log"]
            .into_iter()
            .collect();
        assert_eq!(
            evaluate_conflict(
                TransferConflictPolicy::Rename,
                src_newer,
                Some(existing),
                "/srv/app.log",
                |p| taken.contains(p)
            ),
            ConflictDecision::RenameTo("/srv/app (3).log".to_string())
        );
    }

    #[test]
    fn rename_candidates_preserve_extensions_compound_archives_and_dotfiles() {
        assert_eq!(
            generate_renamed_candidate("/var/data/report.txt", 1),
            "/var/data/report (1).txt"
        );
        assert_eq!(
            generate_renamed_candidate("/var/data/backup.tar.gz", 2),
            "/var/data/backup (2).tar.gz"
        );
        assert_eq!(
            generate_renamed_candidate("/home/alice/.bashrc", 1),
            "/home/alice/.bashrc (1)"
        );
        assert_eq!(
            generate_renamed_candidate("/home/alice/.env.local", 1),
            "/home/alice/.env (1).local"
        );
        assert_eq!(generate_renamed_candidate("README", 3), "README (3)");
        assert_eq!(
            generate_renamed_candidate(r"C:\Users\dev\notes.md", 1),
            r"C:\Users\dev\notes (1).md"
        );
    }

    #[test]
    fn resolve_local_conflict_detects_existing_and_renames() {
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("pawsh-conflict-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("config.toml");
        let first_rename = dir.join("config (1).toml");
        std::fs::write(&target, b"v1").unwrap();
        std::fs::write(&first_rename, b"v2").unwrap();

        let decision = resolve_local_conflict(
            TransferConflictPolicy::Rename,
            ConflictTargetInfo::new(2, Some(10)),
            &target,
        )
        .unwrap();
        assert_eq!(
            decision,
            ConflictDecision::RenameTo(dir.join("config (2).toml").to_string_lossy().into_owned())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
