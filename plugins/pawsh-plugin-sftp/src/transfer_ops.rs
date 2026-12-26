//! Non-blocking async transfer, local filesystem, preview temp-staging, and localized error
//! formatting helpers for `pawsh.sftp`.
//!
//! All SFTP operations take `&SftpClient` (via shared `Arc<SftpClient>`) with ZERO outer locks,
//! so interactive conflict prompts and long-running uploads/downloads never block concurrent
//! browsing, stat/ls calls, or other transfers.

use crate::conflict::ConflictResolution;
use crate::i18n::SftpKey;
use crate::state::{LocalEntry, SftpInstanceKey, SftpSharedState};
use crate::transfers::{TransferDirection, TransferId, system_time_to_unix_secs};
use pawsh_ssh::sftp::resolve_local_conflict_async;
use pawsh_ssh::{
    ConflictDecision, ConflictTargetInfo, SftpClient, SftpDirEntry, SftpError, TransferCancelToken,
    TransferProgress, join_remote_path, resolve_remote_conflict, validate_sftp_entry_name,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) enum TransferOutcome {
    Transferred(u64),
    Skipped,
}

/// Formats an [`SftpError`] for user-facing banners, toasts, and transfer status labels with
/// localized timeout messaging (`en` + `zh-CN`).
pub(crate) fn format_sftp_error(err: &SftpError) -> String {
    match err {
        SftpError::Timeout { op, timeout_secs } => {
            pawsh_core::global_i18n().fmt(SftpKey::error_request_timeout(op, *timeout_secs))
        }
        other => other.to_string(),
    }
}

/// Asynchronously lists entries in a local directory using `tokio::fs` (never blocks UI thread).
pub(crate) async fn read_local_dir_async(dir: &Path) -> std::io::Result<Vec<LocalEntry>> {
    let mut rd = tokio::fs::read_dir(dir).await?;
    let mut entries = Vec::new();
    while let Some(de) = rd.next_entry().await? {
        let name = de.file_name().to_string_lossy().into_owned();
        let path = de.path();
        let meta = tokio::fs::metadata(&path).await.ok();
        let is_dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
        let size = meta
            .as_ref()
            .map_or(0, |m| if is_dir { 0 } else { m.len() });
        let modified_secs = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(system_time_to_unix_secs);
        entries.push(LocalEntry {
            name,
            path,
            is_dir,
            size,
            modified_secs,
        });
    }
    Ok(entries)
}

/// Asynchronously stages a remote image preview payload into a private temporary file via
/// `tokio::fs` without blocking async worker threads.
pub(crate) async fn write_preview_image_temp(
    name: &str,
    bytes: &[u8],
) -> std::io::Result<(PathBuf, PathBuf)> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir =
        std::env::temp_dir().join(format!("pawsh-sftp-preview-{}-{nanos}", std::process::id()));
    tokio::fs::create_dir_all(&dir).await?;
    let safe_name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let file_name = if safe_name.is_empty() || safe_name == "." || safe_name == ".." {
        "preview.bin".to_string()
    } else {
        safe_name
    };
    let path = dir.join(file_name);
    tokio::fs::write(&path, bytes).await?;
    Ok((dir, path))
}

/// Shared execution parameters for an active transfer task.
pub(crate) struct TransferExecContext<'a> {
    pub(crate) client: &'a SftpClient,
    pub(crate) key: SftpInstanceKey,
    pub(crate) cancel: &'a TransferCancelToken,
    pub(crate) shared: &'a Arc<SftpSharedState>,
    pub(crate) tid: TransferId,
}

async fn resolve_upload_target_with_prompt(
    ctx: &TransferExecContext<'_>,
    local_path: &Path,
    remote_path: &str,
    source_info: ConflictTargetInfo,
) -> Result<ConflictDecision, SftpError> {
    let default_policy = ctx.shared.config().conflict_policy;
    let effective = ctx
        .shared
        .conflicts
        .effective_policy(ctx.key, default_policy);
    let decision = resolve_remote_conflict(ctx.client, effective, source_info, remote_path).await?;
    let ConflictDecision::PromptRequired { source, existing } = decision else {
        return Ok(decision);
    };

    let file_name = local_path.file_name().map_or_else(
        || remote_path.to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let (_cid, rx) = ctx.shared.conflicts.request_decision(
        ctx.key,
        TransferDirection::Upload,
        file_name,
        local_path.display().to_string(),
        remote_path.to_string(),
        source,
        existing,
    );
    ctx.shared.bump_revision();

    let resolution = rx.await.map_err(|_| SftpError::Cancelled)?;
    if ctx.cancel.is_cancelled() {
        return Err(SftpError::Cancelled);
    }
    match resolution {
        ConflictResolution::Cancel => Err(SftpError::Cancelled),
        ConflictResolution::Apply(chosen_policy) => {
            resolve_remote_conflict(ctx.client, chosen_policy, source_info, remote_path).await
        }
    }
}

async fn resolve_download_target_with_prompt(
    ctx: &TransferExecContext<'_>,
    remote_path: &str,
    local_path: &Path,
    source_info: ConflictTargetInfo,
) -> Result<ConflictDecision, SftpError> {
    let default_policy = ctx.shared.config().conflict_policy;
    let effective = ctx
        .shared
        .conflicts
        .effective_policy(ctx.key, default_policy);
    let decision = resolve_local_conflict_async(effective, source_info, local_path).await?;
    let ConflictDecision::PromptRequired { source, existing } = decision else {
        return Ok(decision);
    };

    let file_name = remote_path
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(remote_path)
        .to_string();
    let (_cid, rx) = ctx.shared.conflicts.request_decision(
        ctx.key,
        TransferDirection::Download,
        file_name,
        remote_path.to_string(),
        local_path.display().to_string(),
        source,
        existing,
    );
    ctx.shared.bump_revision();

    let resolution = rx.await.map_err(|_| SftpError::Cancelled)?;
    if ctx.cancel.is_cancelled() {
        return Err(SftpError::Cancelled);
    }
    match resolution {
        ConflictResolution::Cancel => Err(SftpError::Cancelled),
        ConflictResolution::Apply(chosen_policy) => {
            resolve_local_conflict_async(chosen_policy, source_info, local_path).await
        }
    }
}

pub(crate) async fn upload_path_recursive(
    ctx: &TransferExecContext<'_>,
    local_root: &Path,
    remote_root: &str,
) -> Result<TransferOutcome, SftpError> {
    const MAX_UPLOAD_DEPTH: usize = 64;

    let root_sym_meta = tokio::fs::symlink_metadata(local_root).await?;
    let meta = if root_sym_meta.file_type().is_symlink() {
        tokio::fs::metadata(local_root).await?
    } else {
        root_sym_meta
    };
    let is_dir = meta.is_dir();
    let root_size = if is_dir { 0 } else { meta.len() };
    ctx.shared
        .transfers
        .update_initial_metadata(ctx.tid, is_dir, root_size);
    ctx.shared.bump_revision();

    if !is_dir {
        let source_info = ConflictTargetInfo::from_local_metadata(&meta);
        let target_remote =
            match resolve_upload_target_with_prompt(ctx, local_root, remote_root, source_info)
                .await?
            {
                ConflictDecision::Skip => return Ok(TransferOutcome::Skipped),
                ConflictDecision::Proceed | ConflictDecision::PromptRequired { .. } => {
                    remote_root.to_string()
                }
                ConflictDecision::RenameTo(renamed) => {
                    let new_label = renamed
                        .rsplit('/')
                        .next()
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    ctx.shared.transfers.update_target_paths(
                        ctx.tid,
                        None,
                        Some(renamed.clone()),
                        new_label,
                    );
                    renamed
                }
            };
        let res = ctx
            .client
            .upload_file_resumable(local_root, &target_remote, Some(0), ctx.cancel, |p| {
                ctx.shared.transfers.update_progress(ctx.tid, &p);
                ctx.shared.bump_revision();
            })
            .await?;
        return Ok(TransferOutcome::Transferred(res.total_bytes));
    }

    // Iterative directory walk with symlink-loop and depth protection (non-blocking `tokio::fs`).
    let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
    if let Ok(canon) = tokio::fs::canonicalize(local_root).await {
        visited_dirs.insert(canon);
    }
    let mut dirs_to_visit: Vec<(PathBuf, String, usize)> =
        vec![(local_root.to_path_buf(), remote_root.to_string(), 0)];
    let mut files_to_upload: Vec<(PathBuf, String, ConflictTargetInfo)> = Vec::new();
    let mut remote_dirs: Vec<String> = Vec::new();
    let mut grand_total = 0u64;

    while let Some((ldir, rdir, depth)) = dirs_to_visit.pop() {
        if ctx.cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        remote_dirs.push(rdir.clone());
        if depth >= MAX_UPLOAD_DEPTH {
            tracing::warn!(
                path = %ldir.display(),
                depth,
                "skipping deeply nested local directory during SFTP recursive upload"
            );
            continue;
        }
        let mut rd = tokio::fs::read_dir(&ldir).await?;
        while let Some(de) = rd.next_entry().await? {
            let child_local = de.path();
            let name = de.file_name().to_string_lossy().into_owned();
            let cmeta = tokio::fs::symlink_metadata(&child_local).await?;
            // Skip nested symlinks so cyclic directory links can never cause infinite walks.
            if cmeta.file_type().is_symlink() {
                continue;
            }
            let child_remote = join_remote_path(&rdir, &name);
            if cmeta.is_dir() {
                if let Ok(canon) = tokio::fs::canonicalize(&child_local).await
                    && !visited_dirs.insert(canon)
                {
                    continue;
                }
                dirs_to_visit.push((child_local, child_remote, depth + 1));
            } else if cmeta.is_file() {
                grand_total = grand_total.saturating_add(cmeta.len());
                files_to_upload.push((
                    child_local,
                    child_remote,
                    ConflictTargetInfo::from_local_metadata(&cmeta),
                ));
            }
        }
    }

    for rdir in &remote_dirs {
        if ctx.cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        if let Err(err) = ctx.client.mkdir(rdir, Some(0o755)).await {
            if err.is_timeout() || matches!(err, SftpError::Closed | SftpError::Cancelled) {
                return Err(err);
            }
            if !ctx.client.stat(rdir).await.is_ok_and(|m| m.is_dir()) {
                return Err(err);
            }
        }
    }

    let total_files = files_to_upload.len().max(1);
    let mut cumulative = 0u64;
    for (idx, (lpath, rpath, src_info)) in files_to_upload.iter().enumerate() {
        if ctx.cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let target_remote = match resolve_upload_target_with_prompt(ctx, lpath, rpath, *src_info)
            .await?
        {
            ConflictDecision::Skip => continue,
            ConflictDecision::Proceed | ConflictDecision::PromptRequired { .. } => rpath.clone(),
            ConflictDecision::RenameTo(renamed) => renamed,
        };
        let base = cumulative;
        let res = ctx
            .client
            .upload_file_resumable(lpath, &target_remote, Some(0), ctx.cancel, |p| {
                ctx.shared.transfers.update_progress(
                    ctx.tid,
                    &TransferProgress {
                        bytes_transferred: base + p.bytes_transferred,
                        total_bytes: grand_total.max(base + p.bytes_transferred),
                        current_item: p.current_item,
                        items_completed: idx,
                        items_total: total_files,
                    },
                );
                ctx.shared.bump_revision();
            })
            .await?;
        cumulative += res.total_bytes;
    }
    Ok(TransferOutcome::Transferred(cumulative))
}

pub(crate) async fn download_entry_recursive(
    ctx: &TransferExecContext<'_>,
    entry: &SftpDirEntry,
    local_dest: &Path,
) -> Result<TransferOutcome, SftpError> {
    if !entry.metadata.is_dir() {
        let source_info = ConflictTargetInfo::from_sftp_metadata(&entry.metadata);
        let target_local =
            match resolve_download_target_with_prompt(ctx, &entry.path, local_dest, source_info)
                .await?
            {
                ConflictDecision::Skip => return Ok(TransferOutcome::Skipped),
                ConflictDecision::Proceed | ConflictDecision::PromptRequired { .. } => {
                    local_dest.to_path_buf()
                }
                ConflictDecision::RenameTo(renamed) => {
                    let path = PathBuf::from(&renamed);
                    let new_label = path.file_name().map(|n| n.to_string_lossy().into_owned());
                    ctx.shared.transfers.update_target_paths(
                        ctx.tid,
                        Some(path.clone()),
                        None,
                        new_label,
                    );
                    path
                }
            };
        let res = ctx
            .client
            .download_file_resumable(&entry.path, &target_local, Some(0), ctx.cancel, |p| {
                ctx.shared.transfers.update_progress(ctx.tid, &p);
                ctx.shared.bump_revision();
            })
            .await?;
        return Ok(TransferOutcome::Transferred(res.total_bytes));
    }

    let mut dirs_stack: Vec<(String, PathBuf)> =
        vec![(entry.path.clone(), local_dest.to_path_buf())];
    let mut files_to_dl: Vec<(String, PathBuf, ConflictTargetInfo)> = Vec::new();
    let mut grand_total = 0u64;

    while let Some((rdir, ldir)) = dirs_stack.pop() {
        if ctx.cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        tokio::fs::create_dir_all(&ldir).await?;
        for child in ctx.client.ls(&rdir).await? {
            validate_sftp_entry_name(&child.name)?;
            let child_local = ldir.join(&child.name);
            if child.metadata.is_dir() {
                dirs_stack.push((child.path, child_local));
            } else {
                grand_total = grand_total.saturating_add(child.metadata.size);
                files_to_dl.push((
                    child.path,
                    child_local,
                    ConflictTargetInfo::from_sftp_metadata(&child.metadata),
                ));
            }
        }
    }

    let total_files = files_to_dl.len().max(1);
    let mut cumulative = 0u64;
    for (idx, (rpath, lpath, src_info)) in files_to_dl.iter().enumerate() {
        if ctx.cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let target_local = match resolve_download_target_with_prompt(ctx, rpath, lpath, *src_info)
            .await?
        {
            ConflictDecision::Skip => continue,
            ConflictDecision::Proceed | ConflictDecision::PromptRequired { .. } => lpath.clone(),
            ConflictDecision::RenameTo(renamed) => PathBuf::from(renamed),
        };
        let base = cumulative;
        let res = ctx
            .client
            .download_file_resumable(rpath, &target_local, Some(0), ctx.cancel, |p| {
                ctx.shared.transfers.update_progress(
                    ctx.tid,
                    &TransferProgress {
                        bytes_transferred: base + p.bytes_transferred,
                        total_bytes: grand_total.max(base + p.bytes_transferred),
                        current_item: p.current_item,
                        items_completed: idx,
                        items_total: total_files,
                    },
                );
                ctx.shared.bump_revision();
            })
            .await?;
        cumulative += res.total_bytes;
    }
    Ok(TransferOutcome::Transferred(cumulative))
}
