//! Non-blocking recursive Folder Compare & 1-Way / 2-Way Sync planner with mandatory dry-run
//! preview support.
//!
//! Compares a local directory against a remote SFTP directory using bounded depth & entry caps
//! and async I/O (`tokio::fs` + `&SftpClient`):
//! - Fast **Size + mtime** comparison with configurable clock-skew tolerance (default 2 seconds)
//! - Optional **SHA-256 hash** comparison (local streaming `sha2::Sha256` + remote
//!   `check-file-name`/`check-file-handle` SFTP extension or SSH `exec` fallback, with graceful
//!   fallback note when remote hashing is unavailable)

use crate::sftp::ops::RemoteHashOutcome;
use crate::sftp::remote_edit::encode_hex;
use crate::sftp::{
    SftpClient, SftpError, TransferCancelToken, join_remote_path, validate_sftp_entry_name,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use tokio::io::AsyncReadExt;

/// Default maximum directory nesting depth during folder comparison.
pub const DEFAULT_COMPARE_MAX_DEPTH: usize = 32;

/// Default maximum total entries scanned per side during folder comparison.
pub const DEFAULT_COMPARE_MAX_ENTRIES: usize = 5_000;

/// Default mtime clock-skew tolerance in seconds (`2s`).
pub const DEFAULT_MTIME_TOLERANCE_SECS: u64 = 2;

/// Streaming read buffer size for local SHA-256 hashing (64 KiB).
const LOCAL_HASH_CHUNK_BYTES: usize = 64 * 1024;

/// Comparison strategy between matching local and remote file pairs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareMethod {
    /// Fast size + modification timestamp comparison with `mtime_tolerance_secs` skew window.
    SizeAndMtime { mtime_tolerance_secs: u64 },
    /// Content-level SHA-256 hash comparison (with mtime tie-breaking and graceful fallback).
    Sha256Hash { mtime_tolerance_secs: u64 },
}

impl Default for CompareMethod {
    fn default() -> Self {
        Self::SizeAndMtime {
            mtime_tolerance_secs: DEFAULT_MTIME_TOLERANCE_SECS,
        }
    }
}

impl CompareMethod {
    pub const fn mtime_tolerance_secs(self) -> u64 {
        match self {
            Self::SizeAndMtime {
                mtime_tolerance_secs,
            }
            | Self::Sha256Hash {
                mtime_tolerance_secs,
            } => mtime_tolerance_secs,
        }
    }

    pub const fn uses_hash(self) -> bool {
        matches!(self, Self::Sha256Hash { .. })
    }
}

/// Sync direction controlling how differences map to planned actions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncDirection {
    /// One-way upload from Local -> Remote (flags newer remote files as Conflict; never deletes).
    #[default]
    UploadLocalToRemote,
    /// One-way download from Remote -> Local (flags newer local files as Conflict; never deletes).
    DownloadRemoteToLocal,
    /// Two-way sync propagating newer files both ways and explicitly flagging conflicts.
    TwoWay,
}

/// Classification of a relative path across local and remote directories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareStatus {
    OnlyLocal,
    OnlyRemote,
    LocalNewer,
    RemoteNewer,
    DifferentContent,
    Identical,
    Conflict,
}

/// Planned action displayed in the mandatory dry-run preview before execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlannedSyncAction {
    Upload,
    Download,
    Skip,
    Conflict,
}

impl PlannedSyncAction {
    pub const fn is_executable(self) -> bool {
        matches!(self, Self::Upload | Self::Download)
    }
}

/// Single entry in a [`FolderCompareReport`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompareEntry {
    /// Forward-slash relative path from the compared roots (e.g. `src/main.rs`).
    pub relative_path: String,
    pub is_dir: bool,
    pub local_size: Option<u64>,
    pub remote_size: Option<u64>,
    pub local_mtime: Option<u64>,
    pub remote_mtime: Option<u64>,
    pub local_sha256: Option<String>,
    pub remote_sha256: Option<String>,
    pub status: CompareStatus,
    pub planned_action: PlannedSyncAction,
    /// Whether this entry is checked for execution in the dry-run preview.
    pub selected: bool,
}

impl CompareEntry {
    /// Byte count that will be transferred if this entry executes its current `planned_action`.
    pub fn transfer_bytes(&self) -> u64 {
        if self.is_dir {
            return 0;
        }
        match self.planned_action {
            PlannedSyncAction::Upload => self.local_size.unwrap_or(0),
            PlannedSyncAction::Download => self.remote_size.unwrap_or(0),
            PlannedSyncAction::Skip | PlannedSyncAction::Conflict => 0,
        }
    }
}

/// Options controlling [`compare_folders`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderCompareOptions {
    pub local_root: PathBuf,
    pub remote_root: String,
    pub direction: SyncDirection,
    pub method: CompareMethod,
    pub include_hidden: bool,
    pub max_depth: usize,
    pub max_entries: usize,
}

impl FolderCompareOptions {
    pub fn new(local_root: PathBuf, remote_root: impl Into<String>) -> Self {
        Self {
            local_root,
            remote_root: remote_root.into(),
            direction: SyncDirection::TwoWay,
            method: CompareMethod::default(),
            include_hidden: false,
            max_depth: DEFAULT_COMPARE_MAX_DEPTH,
            max_entries: DEFAULT_COMPARE_MAX_ENTRIES,
        }
    }
}

/// Complete dry-run comparison report and interactive execution plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderCompareReport {
    pub local_root: PathBuf,
    pub remote_root: String,
    pub direction: SyncDirection,
    pub method: CompareMethod,
    pub entries: Vec<CompareEntry>,
    pub truncated: bool,
    /// Populated when SHA-256 comparison was requested but remote hashing was unavailable.
    pub hash_fallback_note: Option<String>,
}

impl FolderCompareReport {
    pub fn planned_upload_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| !e.is_dir && e.selected && e.planned_action == PlannedSyncAction::Upload)
            .count()
    }

    pub fn planned_upload_bytes(&self) -> u64 {
        self.entries
            .iter()
            .filter(|e| !e.is_dir && e.selected && e.planned_action == PlannedSyncAction::Upload)
            .map(CompareEntry::transfer_bytes)
            .sum()
    }

    pub fn planned_download_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| !e.is_dir && e.selected && e.planned_action == PlannedSyncAction::Download)
            .count()
    }

    pub fn planned_download_bytes(&self) -> u64 {
        self.entries
            .iter()
            .filter(|e| !e.is_dir && e.selected && e.planned_action == PlannedSyncAction::Download)
            .map(CompareEntry::transfer_bytes)
            .sum()
    }

    pub fn conflict_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.planned_action == PlannedSyncAction::Conflict)
            .count()
    }

    pub fn skip_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| !e.selected || e.planned_action == PlannedSyncAction::Skip)
            .count()
    }

    pub fn selected_executable_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.selected && e.planned_action.is_executable())
            .count()
    }

    pub fn selected_total_bytes(&self) -> u64 {
        self.planned_upload_bytes()
            .saturating_add(self.planned_download_bytes())
    }

    /// Recomputes `planned_action` and default checkbox selection when the user changes sync mode.
    pub fn recompute_plan_for_direction(&mut self, direction: SyncDirection) {
        self.direction = direction;
        for entry in &mut self.entries {
            let action = planned_action_for(entry.status, entry.is_dir, direction);
            entry.planned_action = action;
            entry.selected = action.is_executable();
        }
    }

    /// Toggles whether a single entry is included in sync execution.
    pub fn toggle_entry_selected(&mut self, relative_path: &str) -> bool {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.relative_path == relative_path)
            && entry.planned_action.is_executable()
        {
            entry.selected = !entry.selected;
            return true;
        }
        false
    }

    /// Explicitly resolves a conflict (or overrides any entry's planned action) to Upload,
    /// Download, or Skip.
    pub fn set_entry_action(&mut self, relative_path: &str, action: PlannedSyncAction) -> bool {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.relative_path == relative_path)
        {
            // Guard against invalid directions when a side doesn't exist.
            match action {
                PlannedSyncAction::Upload if entry.local_size.is_none() && !entry.is_dir => {
                    return false;
                }
                PlannedSyncAction::Download if entry.remote_size.is_none() && !entry.is_dir => {
                    return false;
                }
                _ => {}
            }
            entry.planned_action = action;
            entry.selected = action.is_executable();
            return true;
        }
        false
    }

    /// Selects or deselects all currently executable (Upload / Download) entries.
    pub fn select_all_executable(&mut self, selected: bool) {
        for entry in &mut self.entries {
            if entry.planned_action.is_executable() {
                entry.selected = selected;
            }
        }
    }
}

/// Lightweight side-specific metadata collected during directory scans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScannedEntryMeta {
    pub is_dir: bool,
    pub size: u64,
    pub mtime: Option<u64>,
}

/// Classifies a single relative path from optional local and remote metadata plus optional SHA-256
/// hashes.
pub fn classify_entry_pair(
    local: Option<&ScannedEntryMeta>,
    remote: Option<&ScannedEntryMeta>,
    local_sha256: Option<&str>,
    remote_sha256: Option<&str>,
    mtime_tolerance_secs: u64,
) -> CompareStatus {
    match (local, remote) {
        (Some(_), None) => CompareStatus::OnlyLocal,
        (None, Some(_)) => CompareStatus::OnlyRemote,
        (None, None) => CompareStatus::Identical,
        (Some(l), Some(r)) => {
            if l.is_dir && r.is_dir {
                return CompareStatus::Identical;
            }
            if l.is_dir != r.is_dir {
                return CompareStatus::Conflict;
            }

            // Both sides are regular files.
            if let (Some(lh), Some(rh)) = (local_sha256, remote_sha256) {
                if lh.eq_ignore_ascii_case(rh) {
                    return CompareStatus::Identical;
                }
                return classify_different_files_by_mtime(l, r, mtime_tolerance_secs, true);
            }

            if l.size == r.size {
                match (l.mtime, r.mtime) {
                    (Some(lm), Some(rm)) => {
                        if lm.abs_diff(rm) <= mtime_tolerance_secs {
                            CompareStatus::Identical
                        } else if lm > rm {
                            CompareStatus::LocalNewer
                        } else {
                            CompareStatus::RemoteNewer
                        }
                    }
                    _ => CompareStatus::Identical,
                }
            } else {
                classify_different_files_by_mtime(l, r, mtime_tolerance_secs, false)
            }
        }
    }
}

fn classify_different_files_by_mtime(
    local: &ScannedEntryMeta,
    remote: &ScannedEntryMeta,
    mtime_tolerance_secs: u64,
    same_size_hash_mismatch_allowed: bool,
) -> CompareStatus {
    match (local.mtime, remote.mtime) {
        (Some(lm), Some(rm)) => {
            if lm > rm.saturating_add(mtime_tolerance_secs) {
                CompareStatus::LocalNewer
            } else if rm > lm.saturating_add(mtime_tolerance_secs) {
                CompareStatus::RemoteNewer
            } else if same_size_hash_mismatch_allowed && local.size == remote.size {
                CompareStatus::DifferentContent
            } else {
                CompareStatus::Conflict
            }
        }
        _ => CompareStatus::DifferentContent,
    }
}

/// Maps a [`CompareStatus`] and [`SyncDirection`] into a safe default [`PlannedSyncAction`].
///
/// Never silently deletes files and never silently clobbers ambiguous or opposing-side newer files.
pub fn planned_action_for(
    status: CompareStatus,
    is_dir: bool,
    direction: SyncDirection,
) -> PlannedSyncAction {
    if is_dir {
        return match (status, direction) {
            (
                CompareStatus::OnlyLocal,
                SyncDirection::UploadLocalToRemote | SyncDirection::TwoWay,
            ) => PlannedSyncAction::Upload,
            (
                CompareStatus::OnlyRemote,
                SyncDirection::DownloadRemoteToLocal | SyncDirection::TwoWay,
            ) => PlannedSyncAction::Download,
            (CompareStatus::Conflict, _) => PlannedSyncAction::Conflict,
            _ => PlannedSyncAction::Skip,
        };
    }

    match (status, direction) {
        (CompareStatus::Identical, _)
        | (CompareStatus::OnlyRemote, SyncDirection::UploadLocalToRemote)
        | (CompareStatus::OnlyLocal, SyncDirection::DownloadRemoteToLocal) => {
            PlannedSyncAction::Skip
        }
        (CompareStatus::Conflict, _)
        | (CompareStatus::RemoteNewer, SyncDirection::UploadLocalToRemote)
        | (CompareStatus::LocalNewer, SyncDirection::DownloadRemoteToLocal)
        | (CompareStatus::DifferentContent, SyncDirection::TwoWay) => PlannedSyncAction::Conflict,
        (
            CompareStatus::OnlyLocal | CompareStatus::LocalNewer | CompareStatus::DifferentContent,
            SyncDirection::UploadLocalToRemote,
        )
        | (CompareStatus::OnlyLocal | CompareStatus::LocalNewer, SyncDirection::TwoWay) => {
            PlannedSyncAction::Upload
        }
        (
            CompareStatus::OnlyRemote
            | CompareStatus::RemoteNewer
            | CompareStatus::DifferentContent,
            SyncDirection::DownloadRemoteToLocal,
        )
        | (CompareStatus::OnlyRemote | CompareStatus::RemoteNewer, SyncDirection::TwoWay) => {
            PlannedSyncAction::Download
        }
    }
}

/// Computes a local file's SHA-256 hex digest asynchronously using streaming `tokio::fs::File` reads.
pub async fn hash_local_file_sha256_async(
    path: &Path,
    cancel: &TransferCancelToken,
) -> Result<String, SftpError> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; LOCAL_HASH_CHUNK_BYTES];
    loop {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(encode_hex(&digest))
}

async fn scan_local_tree(
    root: &Path,
    include_hidden: bool,
    max_depth: usize,
    max_entries: usize,
    cancel: &TransferCancelToken,
) -> Result<(BTreeMap<String, ScannedEntryMeta>, bool), SftpError> {
    let mut out = BTreeMap::new();
    let mut truncated = false;
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    if let Ok(canon) = tokio::fs::canonicalize(root).await {
        visited_dirs.insert(canon);
    }

    let mut stack: Vec<(PathBuf, String, usize)> = vec![(root.to_path_buf(), String::new(), 0)];
    while let Some((dir, rel_prefix, depth)) = stack.pop() {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        if depth > max_depth {
            truncated = true;
            continue;
        }
        let mut rd = tokio::fs::read_dir(&dir).await?;
        while let Some(de) = rd.next_entry().await? {
            if cancel.is_cancelled() {
                return Err(SftpError::Cancelled);
            }
            let name = de.file_name().to_string_lossy().into_owned();
            if !include_hidden && name.starts_with('.') {
                continue;
            }
            if validate_sftp_entry_name(&name).is_err() {
                continue;
            }
            let child_path = de.path();
            let Ok(sym_meta) = tokio::fs::symlink_metadata(&child_path).await else {
                continue;
            };
            if sym_meta.file_type().is_symlink() {
                continue;
            }
            if out.len() >= max_entries {
                truncated = true;
                return Ok((out, truncated));
            }
            let rel = if rel_prefix.is_empty() {
                name
            } else {
                format!("{rel_prefix}/{name}")
            };
            let is_dir = sym_meta.is_dir();
            let mtime = sym_meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs());
            out.insert(
                rel.clone(),
                ScannedEntryMeta {
                    is_dir,
                    size: if is_dir { 0 } else { sym_meta.len() },
                    mtime,
                },
            );
            if is_dir {
                if depth < max_depth {
                    if let Ok(canon) = tokio::fs::canonicalize(&child_path).await
                        && !visited_dirs.insert(canon)
                    {
                        continue;
                    }
                    stack.push((child_path, rel, depth + 1));
                } else {
                    truncated = true;
                }
            }
        }
    }

    Ok((out, truncated))
}

async fn scan_remote_tree(
    client: &SftpClient,
    remote_root: &str,
    include_hidden: bool,
    max_depth: usize,
    max_entries: usize,
    cancel: &TransferCancelToken,
) -> Result<(BTreeMap<String, ScannedEntryMeta>, bool), SftpError> {
    let mut out = BTreeMap::new();
    let mut truncated = false;
    let mut stack: Vec<(String, String, usize)> = vec![(remote_root.to_string(), String::new(), 0)];

    while let Some((dir, rel_prefix, depth)) = stack.pop() {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        if depth > max_depth {
            truncated = true;
            continue;
        }
        let remaining = max_entries.saturating_sub(out.len());
        if remaining == 0 {
            truncated = true;
            break;
        }
        let (entries, dir_truncated) = client
            .list_dir_bounded(&dir, remaining + 1, include_hidden, None, cancel)
            .await?;
        if dir_truncated {
            truncated = true;
        }
        for entry in entries {
            if cancel.is_cancelled() {
                return Err(SftpError::Cancelled);
            }
            if entry.metadata.is_symlink() {
                continue;
            }
            if out.len() >= max_entries {
                truncated = true;
                return Ok((out, truncated));
            }
            let rel = if rel_prefix.is_empty() {
                entry.name.clone()
            } else {
                format!("{rel_prefix}/{}", entry.name)
            };
            let is_dir = entry.metadata.is_dir();
            out.insert(
                rel.clone(),
                ScannedEntryMeta {
                    is_dir,
                    size: if is_dir { 0 } else { entry.metadata.size },
                    mtime: entry.metadata.mtime,
                },
            );
            if is_dir {
                if depth < max_depth {
                    stack.push((entry.path, rel, depth + 1));
                } else {
                    truncated = true;
                }
            }
        }
    }

    Ok((out, truncated))
}

/// Recursively compares `options.local_root` and `options.remote_root` without blocking the UI
/// thread, producing a dry-run [`FolderCompareReport`].
pub async fn compare_folders(
    client: &SftpClient,
    options: &FolderCompareOptions,
    cancel: &TransferCancelToken,
) -> Result<FolderCompareReport, SftpError> {
    if cancel.is_cancelled() {
        return Err(SftpError::Cancelled);
    }
    let max_depth = options.max_depth.clamp(1, 64);
    let max_entries = options.max_entries.clamp(1, 50_000);

    let (local_res, remote_res) = tokio::join!(
        scan_local_tree(
            &options.local_root,
            options.include_hidden,
            max_depth,
            max_entries,
            cancel
        ),
        scan_remote_tree(
            client,
            &options.remote_root,
            options.include_hidden,
            max_depth,
            max_entries,
            cancel
        )
    );
    let (local_map, local_trunc) = local_res?;
    let (remote_map, remote_trunc) = remote_res?;

    let mut all_paths: BTreeSet<String> = BTreeSet::new();
    for k in local_map.keys() {
        all_paths.insert(k.clone());
    }
    for k in remote_map.keys() {
        all_paths.insert(k.clone());
    }

    let tolerance = options.method.mtime_tolerance_secs();
    let want_hash = options.method.uses_hash();
    let mut remote_hash_disabled = false;
    let mut hash_fallback_note: Option<String> = None;
    let mut entries = Vec::with_capacity(all_paths.len());

    for rel in all_paths {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let l = local_map.get(&rel);
        let r = remote_map.get(&rel);

        let mut local_sha256 = None;
        let mut remote_sha256 = None;
        if want_hash
            && !remote_hash_disabled
            && let (Some(lm), Some(rm)) = (l, r)
            && !lm.is_dir
            && !rm.is_dir
        {
            let remote_full = join_remote_path(&options.remote_root, &rel);
            match client.hash_remote_file_sha256(&remote_full).await? {
                RemoteHashOutcome::Sha256 { hex, .. } => {
                    let local_full = join_local_relative(&options.local_root, &rel);
                    let l_hex = hash_local_file_sha256_async(&local_full, cancel).await?;
                    local_sha256 = Some(l_hex);
                    remote_sha256 = Some(hex);
                }
                RemoteHashOutcome::Unavailable(reason) => {
                    remote_hash_disabled = true;
                    hash_fallback_note = Some(reason);
                }
            }
        }

        let is_dir = match (l, r) {
            (Some(lm), Some(rm)) => lm.is_dir && rm.is_dir,
            (Some(lm), None) => lm.is_dir,
            (None, Some(rm)) => rm.is_dir,
            (None, None) => false,
        };
        let status = classify_entry_pair(
            l,
            r,
            local_sha256.as_deref(),
            remote_sha256.as_deref(),
            tolerance,
        );
        let planned_action = planned_action_for(status, is_dir, options.direction);
        let selected = planned_action.is_executable();

        entries.push(CompareEntry {
            relative_path: rel,
            is_dir,
            local_size: l.map(|m| m.size),
            remote_size: r.map(|m| m.size),
            local_mtime: l.and_then(|m| m.mtime),
            remote_mtime: r.and_then(|m| m.mtime),
            local_sha256,
            remote_sha256,
            status,
            planned_action,
            selected,
        });
    }

    Ok(FolderCompareReport {
        local_root: options.local_root.clone(),
        remote_root: options.remote_root.clone(),
        direction: options.direction,
        method: options.method,
        entries,
        truncated: local_trunc || remote_trunc,
        hash_fallback_note,
    })
}

fn join_local_relative(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for seg in rel.split('/') {
        if !seg.is_empty() {
            path.push(seg);
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sftp::protocol::{
        EXT_CHECK_FILE_NAME, FileAttributes, PacketReader, PacketWriter, SSH_FX_EOF,
        SSH_FX_NO_SUCH_FILE, SSH_FX_OK, SSH_FX_OP_UNSUPPORTED, SSH_FXP_CLOSE, SSH_FXP_EXTENDED,
        SSH_FXP_EXTENDED_REPLY, SSH_FXP_HANDLE, SSH_FXP_INIT, SSH_FXP_NAME, SSH_FXP_OPENDIR,
        SSH_FXP_READDIR, SSH_FXP_STATUS, SSH_FXP_VERSION, read_packet, write_packet,
    };
    use crate::sftp::remote_edit::compute_sha256;
    use std::collections::HashMap;

    #[test]
    fn classify_pair_and_sync_plans_cover_all_statuses_and_directions() {
        let f = |size: u64, mtime: u64| ScannedEntryMeta {
            is_dir: false,
            size,
            mtime: Some(mtime),
        };
        let d = ScannedEntryMeta {
            is_dir: true,
            size: 0,
            mtime: Some(1_000),
        };

        assert_eq!(
            classify_entry_pair(Some(&f(10, 100)), None, None, None, 2),
            CompareStatus::OnlyLocal
        );
        assert_eq!(
            classify_entry_pair(None, Some(&f(10, 100)), None, None, 2),
            CompareStatus::OnlyRemote
        );
        // Same size + within 2s tolerance => Identical
        assert_eq!(
            classify_entry_pair(Some(&f(10, 100)), Some(&f(10, 102)), None, None, 2),
            CompareStatus::Identical
        );
        // Same size + beyond tolerance => LocalNewer / RemoteNewer
        assert_eq!(
            classify_entry_pair(Some(&f(10, 105)), Some(&f(10, 100)), None, None, 2),
            CompareStatus::LocalNewer
        );
        assert_eq!(
            classify_entry_pair(Some(&f(10, 100)), Some(&f(10, 105)), None, None, 2),
            CompareStatus::RemoteNewer
        );
        // Different size + same mtime within tolerance => Conflict
        assert_eq!(
            classify_entry_pair(Some(&f(10, 100)), Some(&f(20, 101)), None, None, 2),
            CompareStatus::Conflict
        );
        // File vs Dir => Conflict
        assert_eq!(
            classify_entry_pair(Some(&f(10, 100)), Some(&d), None, None, 2),
            CompareStatus::Conflict
        );
        // Hash equality overrides mtime difference => Identical
        assert_eq!(
            classify_entry_pair(
                Some(&f(10, 100)),
                Some(&f(10, 500)),
                Some("aaaa"),
                Some("aaaa"),
                2
            ),
            CompareStatus::Identical
        );
        // Same size + same mtime + different hash => DifferentContent
        assert_eq!(
            classify_entry_pair(
                Some(&f(10, 100)),
                Some(&f(10, 100)),
                Some("aaaa"),
                Some("bbbb"),
                2
            ),
            CompareStatus::DifferentContent
        );

        // Planned actions never silently clobber opposing newer files or conflicts
        assert_eq!(
            planned_action_for(
                CompareStatus::OnlyLocal,
                false,
                SyncDirection::UploadLocalToRemote
            ),
            PlannedSyncAction::Upload
        );
        assert_eq!(
            planned_action_for(
                CompareStatus::OnlyRemote,
                false,
                SyncDirection::UploadLocalToRemote
            ),
            PlannedSyncAction::Skip
        );
        assert_eq!(
            planned_action_for(
                CompareStatus::RemoteNewer,
                false,
                SyncDirection::UploadLocalToRemote
            ),
            PlannedSyncAction::Conflict
        );
        assert_eq!(
            planned_action_for(
                CompareStatus::OnlyRemote,
                false,
                SyncDirection::DownloadRemoteToLocal
            ),
            PlannedSyncAction::Download
        );
        assert_eq!(
            planned_action_for(
                CompareStatus::LocalNewer,
                false,
                SyncDirection::DownloadRemoteToLocal
            ),
            PlannedSyncAction::Conflict
        );
        assert_eq!(
            planned_action_for(CompareStatus::LocalNewer, false, SyncDirection::TwoWay),
            PlannedSyncAction::Upload
        );
        assert_eq!(
            planned_action_for(CompareStatus::RemoteNewer, false, SyncDirection::TwoWay),
            PlannedSyncAction::Download
        );
        assert_eq!(
            planned_action_for(
                CompareStatus::DifferentContent,
                false,
                SyncDirection::TwoWay
            ),
            PlannedSyncAction::Conflict
        );
        assert_eq!(
            planned_action_for(CompareStatus::Conflict, false, SyncDirection::TwoWay),
            PlannedSyncAction::Conflict
        );
    }

    async fn spawn_mock_compare_server(
        remote_root: PathBuf,
        advertise_check_file: bool,
    ) -> (SftpClient, tokio::task::JoinHandle<()>) {
        let (client_stream, mut server_stream) = tokio::io::duplex(256 * 1024);
        let srv = tokio::spawn(async move {
            let status_pkt = |req_id: u32, code: u32, msg: &str| {
                let mut w = PacketWriter::new(SSH_FXP_STATUS);
                w.write_u32(req_id);
                w.write_u32(code);
                w.write_str(msg);
                w.write_str("");
                w.finish()
            };
            let init = read_packet(&mut server_stream).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            if advertise_check_file {
                ver.write_str(EXT_CHECK_FILE_NAME);
                ver.write_str("1");
            }
            write_packet(&mut server_stream, &ver.finish())
                .await
                .unwrap();

            let resolve = |p: &str| {
                let trimmed = p.trim_start_matches('/');
                if trimmed.is_empty() || trimmed == "." {
                    remote_root.clone()
                } else {
                    remote_root.join(trimmed)
                }
            };

            let mut dir_handles: HashMap<Vec<u8>, (PathBuf, bool)> = HashMap::new();
            let mut next_h = 1u32;

            while let Ok(pkt) = read_packet(&mut server_stream).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(req_id) = r.read_u32() else { break };
                let reply = match pkt.packet_type {
                    SSH_FXP_OPENDIR => {
                        let p = r.read_str().unwrap_or_default();
                        let path = resolve(&p);
                        if path.is_dir() {
                            let h = next_h.to_be_bytes().to_vec();
                            next_h += 1;
                            dir_handles.insert(h.clone(), (path, false));
                            let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                            w.write_u32(req_id);
                            w.write_bytes(&h);
                            w.finish()
                        } else {
                            status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "no such dir")
                        }
                    }
                    SSH_FXP_READDIR => {
                        let h = r.read_bytes().unwrap_or_default();
                        if let Some((path, done)) = dir_handles.get_mut(&h) {
                            if *done {
                                status_pkt(req_id, SSH_FX_EOF, "eof")
                            } else {
                                *done = true;
                                let mut entries = Vec::new();
                                if let Ok(rd) = std::fs::read_dir(&*path) {
                                    for de in rd.flatten() {
                                        if let Ok(meta) = de.metadata() {
                                            let name =
                                                de.file_name().to_string_lossy().into_owned();
                                            let mode =
                                                if meta.is_dir() { 0o040755 } else { 0o100644 };
                                            let mtime = meta
                                                .modified()
                                                .ok()
                                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                                .and_then(|d| u32::try_from(d.as_secs()).ok());
                                            entries.push((name, meta.len(), mode, mtime));
                                        }
                                    }
                                }
                                if entries.is_empty() {
                                    status_pkt(req_id, SSH_FX_EOF, "eof")
                                } else {
                                    let mut w = PacketWriter::new(SSH_FXP_NAME);
                                    w.write_u32(req_id);
                                    w.write_u32(u32::try_from(entries.len()).unwrap_or(0));
                                    for (name, size, mode, mtime) in entries {
                                        w.write_str(&name);
                                        w.write_str(&name);
                                        w.write_attrs(&FileAttributes {
                                            size: Some(size),
                                            permissions: Some(mode),
                                            atime: mtime,
                                            mtime,
                                            ..Default::default()
                                        });
                                    }
                                    w.finish()
                                }
                            }
                        } else {
                            status_pkt(req_id, 4, "bad handle")
                        }
                    }
                    SSH_FXP_CLOSE => {
                        let h = r.read_bytes().unwrap_or_default();
                        dir_handles.remove(&h);
                        status_pkt(req_id, SSH_FX_OK, "ok")
                    }
                    SSH_FXP_EXTENDED => {
                        let ext = r.read_str().unwrap_or_default();
                        if advertise_check_file && ext == EXT_CHECK_FILE_NAME {
                            let p = r.read_str().unwrap_or_default();
                            let _alg = r.read_str().unwrap_or_default();
                            let _off = r.read_u64().unwrap_or(0);
                            let _len = r.read_u64().unwrap_or(0);
                            let _blk = r.read_u32().unwrap_or(0);
                            match std::fs::read(resolve(&p)) {
                                Ok(bytes) => {
                                    let digest = compute_sha256(&bytes);
                                    let mut w = PacketWriter::new(SSH_FXP_EXTENDED_REPLY);
                                    w.write_u32(req_id);
                                    w.write_str("sha256");
                                    let mut framed = w.finish();
                                    framed.extend_from_slice(&digest);
                                    let body_len =
                                        u32::try_from(framed.len() - 4).unwrap_or(u32::MAX);
                                    framed[..4].copy_from_slice(&body_len.to_be_bytes());
                                    framed
                                }
                                Err(_) => status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "not found"),
                            }
                        } else {
                            status_pkt(req_id, SSH_FX_OP_UNSUPPORTED, "unsupported")
                        }
                    }
                    _ => status_pkt(req_id, SSH_FX_OP_UNSUPPORTED, "unsupported"),
                };
                if write_packet(&mut server_stream, &reply).await.is_err() {
                    break;
                }
            }
        });
        let client = SftpClient::from_stream(client_stream).await.unwrap();
        (client, srv)
    }

    #[tokio::test]
    async fn compare_folders_supports_size_mtime_hash_dry_run_toggles_and_graceful_fallback() {
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base =
            std::env::temp_dir().join(format!("pawsh-sftp-compare-{}-{nanos}", std::process::id()));
        let local_root = base.join("local");
        let remote_root = base.join("remote");
        std::fs::create_dir_all(local_root.join("sub")).unwrap();
        std::fs::create_dir_all(remote_root.join("sub")).unwrap();

        std::fs::write(local_root.join("only_local.txt"), b"local-only").unwrap();
        std::fs::write(remote_root.join("only_remote.txt"), b"remote-only!!").unwrap();
        std::fs::write(local_root.join("same.txt"), b"identical").unwrap();
        std::fs::write(remote_root.join("same.txt"), b"identical").unwrap();
        // Same byte length (6 bytes) and nearly identical mtime, but different content!
        std::fs::write(local_root.join("sub").join("flip.bin"), b"AAAAAA").unwrap();
        std::fs::write(remote_root.join("sub").join("flip.bin"), b"BBBBBB").unwrap();

        let (client, srv) = spawn_mock_compare_server(remote_root.clone(), true).await;
        let cancel = TransferCancelToken::new();

        // 1. SHA-256 hash comparison catches `sub/flip.bin` same-size content difference!
        let mut opts = FolderCompareOptions::new(local_root.clone(), "/");
        opts.direction = SyncDirection::TwoWay;
        opts.method = CompareMethod::Sha256Hash {
            mtime_tolerance_secs: 2,
        };
        let mut report = compare_folders(&client, &opts, &cancel).await.unwrap();
        assert!(report.hash_fallback_note.is_none());

        let find_entry = |rep: &FolderCompareReport, p: &str| {
            rep.entries
                .iter()
                .find(|e| e.relative_path == p)
                .unwrap()
                .clone()
        };
        assert_eq!(
            find_entry(&report, "only_local.txt").status,
            CompareStatus::OnlyLocal
        );
        assert_eq!(
            find_entry(&report, "only_local.txt").planned_action,
            PlannedSyncAction::Upload
        );
        assert_eq!(
            find_entry(&report, "only_remote.txt").status,
            CompareStatus::OnlyRemote
        );
        assert_eq!(
            find_entry(&report, "only_remote.txt").planned_action,
            PlannedSyncAction::Download
        );
        assert_eq!(
            find_entry(&report, "same.txt").status,
            CompareStatus::Identical
        );
        assert_eq!(
            find_entry(&report, "same.txt").planned_action,
            PlannedSyncAction::Skip
        );
        assert_eq!(
            find_entry(&report, "sub/flip.bin").status,
            CompareStatus::DifferentContent
        );
        assert_eq!(
            find_entry(&report, "sub/flip.bin").planned_action,
            PlannedSyncAction::Conflict
        );
        assert_eq!(report.conflict_count(), 1);
        assert_eq!(report.planned_upload_count(), 1);
        assert_eq!(report.planned_upload_bytes(), 10);
        assert_eq!(report.planned_download_count(), 1);
        assert_eq!(report.planned_download_bytes(), 13);

        // User resolves conflict explicitly to Upload and toggles checkbox off on only_local.txt.
        assert!(report.set_entry_action("sub/flip.bin", PlannedSyncAction::Upload));
        assert_eq!(report.conflict_count(), 0);
        assert_eq!(report.planned_upload_count(), 2);
        assert_eq!(report.planned_upload_bytes(), 16);
        assert!(report.toggle_entry_selected("only_local.txt"));
        assert_eq!(report.planned_upload_count(), 1);
        assert_eq!(report.planned_upload_bytes(), 6);

        // Switching direction to 1-Way Upload skips OnlyRemote.
        report.recompute_plan_for_direction(SyncDirection::UploadLocalToRemote);
        assert_eq!(
            find_entry(&report, "only_remote.txt").planned_action,
            PlannedSyncAction::Skip
        );
        assert_eq!(
            find_entry(&report, "sub/flip.bin").planned_action,
            PlannedSyncAction::Upload
        );

        client.close().await.unwrap();
        let _ = srv.await;

        // 2. When server does NOT advertise check-file extensions, hash mode gracefully falls back
        //    to size+mtime and populates `hash_fallback_note`.
        let (client_no_hash, srv2) = spawn_mock_compare_server(remote_root.clone(), false).await;
        let fallback_report = compare_folders(&client_no_hash, &opts, &cancel)
            .await
            .unwrap();
        assert!(fallback_report.hash_fallback_note.is_some());
        client_no_hash.close().await.unwrap();
        let _ = srv2.await;

        let _ = std::fs::remove_dir_all(&base);
    }
}
