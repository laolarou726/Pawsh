//! Non-blocking async parallel transfer scheduling, automatic reconnect/partial-failure resume,
//! local filesystem listing, preview temp-staging, and localized error formatting helpers for
//! `pawsh.sftp`.
//!
//! All SFTP operations take `&SftpClient` (via shared `Arc<SftpClient>`) with ZERO outer locks,
//! so up to `max_parallel_transfers` (`1..=8`, default `3`) uploads and downloads run concurrently
//! without blocking directory browsing, `stat`/`ls` calls, or interactive conflict prompts.

use crate::conflict::ConflictResolution;
use crate::history::{NewTransferHistoryRecord, TransferHistoryStatus};
use crate::i18n::SftpKey;
use crate::local_fs::normalize_local_path_buf;
use crate::state::{LocalEntry, SftpInstanceKey, SftpSharedState};
use crate::transfers::{
    DEFAULT_MAX_AUTO_RESUME_RETRIES, TransferDirection, TransferId, system_time_to_unix_secs,
};
use pawsh_ssh::sftp::protocol::{SSH_FX_CONNECTION_LOST, SSH_FX_NO_CONNECTION};
use pawsh_ssh::sftp::resolve_local_conflict_async;
use pawsh_ssh::{
    ConflictDecision, ConflictTargetInfo, ResumableTransferResult, SftpClient, SftpDirEntry,
    SftpError, SftpFileKind, TransferCancelToken, TransferProgress, join_remote_path,
    resolve_remote_conflict, validate_sftp_entry_name,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(crate) enum TransferOutcome {
    Transferred {
        bytes: u64,
        resumed_from_offset: u64,
    },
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

/// Returns `true` when `err` represents a transient transport/disconnect/timeout failure that
/// can be safely retried by probing the verified partial byte offset and resuming.
pub(crate) fn is_resumable_transfer_error(err: &SftpError) -> bool {
    match err {
        SftpError::Closed | SftpError::Timeout { .. } | SftpError::Transport(_) => true,
        SftpError::Status { code, .. } => {
            *code == SSH_FX_CONNECTION_LOST || *code == SSH_FX_NO_CONNECTION
        }
        SftpError::Protocol(msg) => {
            let lower = msg.to_ascii_lowercase();
            lower.contains("stream closed")
                || lower.contains("write failed")
                || lower.contains("channel closed")
                || lower.contains("unexpected eof")
        }
        SftpError::Io(io_err) => matches!(
            io_err.kind(),
            std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::UnexpectedEof
        ),
        SftpError::Cancelled => false,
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
        let is_dir = match meta.as_ref() {
            Some(m) => m.is_dir(),
            None => de.file_type().await.is_ok_and(|ft| ft.is_dir()),
        };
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
    pub(crate) client: Arc<SftpClient>,
    pub(crate) key: SftpInstanceKey,
    pub(crate) cancel: &'a TransferCancelToken,
    pub(crate) shared: &'a Arc<SftpSharedState>,
    pub(crate) tid: TransferId,
}

impl TransferExecContext<'_> {
    /// Refreshes the active client after a transient disconnect/reconnect if a newer open client
    /// is installed on the instance, or attempts to reopen the SFTP subsystem channel.
    async fn recover_client_for_retry(&mut self, attempt: u8) {
        let delay = Duration::from_millis(120 * u64::from(attempt.max(1)));
        let deadline = Instant::now() + delay;
        while Instant::now() < deadline {
            if self.cancel.is_cancelled() {
                return;
            }
            if let Some(latest) = self.shared.active_client(self.key)
                && !Arc::ptr_eq(&latest, &self.client)
                && !latest.is_closed()
            {
                self.client = latest;
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        if let Some(latest) = self.shared.active_client(self.key)
            && !latest.is_closed()
        {
            self.client = latest;
            return;
        }
        if (self.client.is_closed() || self.client.is_stale_epoch())
            && self.client.live_session().is_some()
            && let Err(err) = self.client.reopen_channel().await
        {
            tracing::debug!(%err, "SFTP channel reopen during auto-resume attempt failed");
        }
    }
}

/// Executes a single-file upload with bounded automatic resume after transient disconnects or
/// partial failures. Always verifies the partial destination size before seeking.
async fn upload_single_with_auto_resume<F>(
    ctx: &mut TransferExecContext<'_>,
    local_path: &Path,
    remote_path: &str,
    initial_resume_offset: Option<u64>,
    mut on_progress: F,
) -> Result<ResumableTransferResult, SftpError>
where
    F: FnMut(TransferProgress),
{
    let mut attempt = 0u8;
    let mut next_offset = initial_resume_offset;
    let mut highest_resumed_offset = 0u64;

    loop {
        if ctx.cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let client = Arc::clone(&ctx.client);
        match client
            .upload_file_resumable(
                local_path,
                remote_path,
                next_offset,
                ctx.cancel,
                &mut on_progress,
            )
            .await
        {
            Ok(mut res) => {
                if res.resumed_from_offset > highest_resumed_offset {
                    highest_resumed_offset = res.resumed_from_offset;
                }
                res.resumed_from_offset = highest_resumed_offset;
                if highest_resumed_offset > 0 {
                    ctx.shared
                        .transfers
                        .set_resumed_from_offset(ctx.tid, highest_resumed_offset);
                    ctx.shared.bump_revision();
                }
                return Ok(res);
            }
            Err(err)
                if attempt < DEFAULT_MAX_AUTO_RESUME_RETRIES
                    && !ctx.cancel.is_cancelled()
                    && is_resumable_transfer_error(&err) =>
            {
                attempt = attempt.saturating_add(1);
                let partial_hint = ctx
                    .shared
                    .transfers
                    .get(ctx.tid)
                    .map_or(0, |item| item.bytes_transferred);
                tracing::warn!(
                    transfer_id = ctx.tid.0,
                    attempt,
                    partial_hint,
                    %err,
                    "transient SFTP upload error; scheduling verified partial-offset auto-resume"
                );
                ctx.shared
                    .transfers
                    .mark_auto_resuming(ctx.tid, attempt, partial_hint);
                ctx.shared.bump_revision();
                ctx.recover_client_for_retry(attempt).await;
                // Auto-probe verified partial offset on destination (`None`).
                next_offset = None;
            }
            Err(err) => return Err(err),
        }
    }
}

/// Executes a single-file download with bounded automatic resume after transient disconnects or
/// partial failures. Always verifies the partial local size before seeking.
async fn download_single_with_auto_resume<F>(
    ctx: &mut TransferExecContext<'_>,
    remote_path: &str,
    local_path: &Path,
    initial_resume_offset: Option<u64>,
    mut on_progress: F,
) -> Result<ResumableTransferResult, SftpError>
where
    F: FnMut(TransferProgress),
{
    let mut attempt = 0u8;
    let mut next_offset = initial_resume_offset;
    let mut highest_resumed_offset = 0u64;

    loop {
        if ctx.cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let client = Arc::clone(&ctx.client);
        match client
            .download_file_resumable(
                remote_path,
                local_path,
                next_offset,
                ctx.cancel,
                &mut on_progress,
            )
            .await
        {
            Ok(mut res) => {
                if res.resumed_from_offset > highest_resumed_offset {
                    highest_resumed_offset = res.resumed_from_offset;
                }
                res.resumed_from_offset = highest_resumed_offset;
                if highest_resumed_offset > 0 {
                    ctx.shared
                        .transfers
                        .set_resumed_from_offset(ctx.tid, highest_resumed_offset);
                    ctx.shared.bump_revision();
                }
                return Ok(res);
            }
            Err(err)
                if attempt < DEFAULT_MAX_AUTO_RESUME_RETRIES
                    && !ctx.cancel.is_cancelled()
                    && is_resumable_transfer_error(&err) =>
            {
                attempt = attempt.saturating_add(1);
                let partial_hint = tokio::fs::metadata(local_path).await.map_or_else(
                    |_| {
                        ctx.shared
                            .transfers
                            .get(ctx.tid)
                            .map_or(0, |item| item.bytes_transferred)
                    },
                    |m| m.len(),
                );
                tracing::warn!(
                    transfer_id = ctx.tid.0,
                    attempt,
                    partial_hint,
                    %err,
                    "transient SFTP download error; scheduling verified partial-offset auto-resume"
                );
                ctx.shared
                    .transfers
                    .mark_auto_resuming(ctx.tid, attempt, partial_hint);
                ctx.shared.bump_revision();
                ctx.recover_client_for_retry(attempt).await;
                next_offset = None;
            }
            Err(err) => return Err(err),
        }
    }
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
    let decision =
        resolve_remote_conflict(&ctx.client, effective, source_info, remote_path).await?;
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
            resolve_remote_conflict(&ctx.client, chosen_policy, source_info, remote_path).await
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
    ctx: &mut TransferExecContext<'_>,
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
        let shared_prog = Arc::clone(ctx.shared);
        let tid = ctx.tid;
        let res =
            upload_single_with_auto_resume(ctx, local_root, &target_remote, Some(0), move |p| {
                shared_prog.transfers.update_progress(tid, &p);
                shared_prog.bump_revision();
            })
            .await?;
        return Ok(TransferOutcome::Transferred {
            bytes: res.total_bytes,
            resumed_from_offset: res.resumed_from_offset,
        });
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
    let mut max_resumed = 0u64;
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
        let shared_prog = Arc::clone(ctx.shared);
        let tid = ctx.tid;
        let res = upload_single_with_auto_resume(ctx, lpath, &target_remote, Some(0), move |p| {
            shared_prog.transfers.update_progress(
                tid,
                &TransferProgress {
                    bytes_transferred: base + p.bytes_transferred,
                    total_bytes: grand_total.max(base + p.bytes_transferred),
                    current_item: p.current_item,
                    items_completed: idx,
                    items_total: total_files,
                },
            );
            shared_prog.bump_revision();
        })
        .await?;
        cumulative += res.total_bytes;
        max_resumed = max_resumed.max(res.resumed_from_offset);
    }
    Ok(TransferOutcome::Transferred {
        bytes: cumulative,
        resumed_from_offset: max_resumed,
    })
}

pub(crate) async fn download_entry_recursive(
    ctx: &mut TransferExecContext<'_>,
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
        let shared_prog = Arc::clone(ctx.shared);
        let tid = ctx.tid;
        let res =
            download_single_with_auto_resume(ctx, &entry.path, &target_local, Some(0), move |p| {
                shared_prog.transfers.update_progress(tid, &p);
                shared_prog.bump_revision();
            })
            .await?;
        return Ok(TransferOutcome::Transferred {
            bytes: res.total_bytes,
            resumed_from_offset: res.resumed_from_offset,
        });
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
    let mut max_resumed = 0u64;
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
        let shared_prog = Arc::clone(ctx.shared);
        let tid = ctx.tid;
        let res = download_single_with_auto_resume(ctx, rpath, &target_local, Some(0), move |p| {
            shared_prog.transfers.update_progress(
                tid,
                &TransferProgress {
                    bytes_transferred: base + p.bytes_transferred,
                    total_bytes: grand_total.max(base + p.bytes_transferred),
                    current_item: p.current_item,
                    items_completed: idx,
                    items_total: total_files,
                },
            );
            shared_prog.bump_revision();
        })
        .await?;
        cumulative += res.total_bytes;
        max_resumed = max_resumed.max(res.resumed_from_offset);
    }
    Ok(TransferOutcome::Transferred {
        bytes: cumulative,
        resumed_from_offset: max_resumed,
    })
}

/// Resumes a single transfer item with bounded auto-resume retries and history recording.
pub(crate) async fn execute_resumed_transfer(
    ctx: &mut TransferExecContext<'_>,
    direction: TransferDirection,
    local_path: &Path,
    remote_path: &str,
) -> Result<ResumableTransferResult, SftpError> {
    let shared_prog = Arc::clone(ctx.shared);
    let tid = ctx.tid;
    match direction {
        TransferDirection::Upload => {
            upload_single_with_auto_resume(ctx, local_path, remote_path, None, move |p| {
                shared_prog.transfers.update_progress(tid, &p);
                shared_prog.bump_revision();
            })
            .await
        }
        TransferDirection::Download => {
            download_single_with_auto_resume(ctx, remote_path, local_path, None, move |p| {
                shared_prog.transfers.update_progress(tid, &p);
                shared_prog.bump_revision();
            })
            .await
        }
    }
}

/// Records the terminal status of a transfer into [`crate::history::TransferHistoryStore`]
/// (persisted off the UI thread).
pub(crate) fn record_transfer_history(
    shared: &Arc<SftpSharedState>,
    key: SftpInstanceKey,
    tid: TransferId,
    status: TransferHistoryStatus,
    error: Option<String>,
    override_bytes: Option<u64>,
    override_resumed_offset: Option<u64>,
) {
    let Some(item) = shared.transfers.get(tid) else {
        return;
    };
    let host_label = shared.connection_label(key).unwrap_or_default();
    let bytes = override_bytes.unwrap_or(item.bytes_transferred);
    let resumed_from_offset = override_resumed_offset.unwrap_or(item.resumed_from_offset);
    let duration_ms = item.elapsed_ms();
    let total_bytes = item.total_bytes.max(bytes);
    let handle = shared.tokio_handle();
    shared.transfer_history.record(
        NewTransferHistoryRecord {
            host_label,
            direction: item.direction,
            file_name: item.label,
            local_path: item.local_path,
            remote_path: item.remote_path,
            is_directory: item.is_directory,
            bytes_transferred: bytes,
            total_bytes,
            duration_ms,
            status,
            error,
            resumed_from_offset,
        },
        Some(&handle),
    );
}

impl SftpSharedState {
    /// Uploads a local file or directory recursively into the instance's active remote directory
    /// using bounded parallel scheduling, automatic partial-offset resume, and conflict evaluation.
    pub fn spawn_upload(self: &Arc<Self>, key: SftpInstanceKey, local_path: PathBuf) {
        let local_path = normalize_local_path_buf(local_path);
        let (remote_dir, cached_hint) = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return;
            };
            let hint = pane
                .snap
                .local_entries
                .iter()
                .find(|entry| entry.path == local_path)
                .map(|entry| (entry.is_dir, entry.size));
            (pane.snap.remote_dir.clone(), hint)
        };
        let name = local_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "upload".to_string());
        let remote_dest = join_remote_path(&remote_dir, &name);
        let (is_dir, initial_size) = cached_hint.unwrap_or((false, 0));
        self.spawn_upload_to_remote_path(key, local_path, remote_dest, is_dir, initial_size);
    }

    /// Uploads `local_path` to an explicit `remote_dest` through the bounded parallel transfer
    /// scheduler (also used by Folder Sync execution and Transfer History retry).
    pub fn spawn_upload_to_remote_path(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        local_path: PathBuf,
        remote_dest: String,
        is_directory: bool,
        initial_size: u64,
    ) {
        let Some(client) = self.active_client(key) else {
            self.set_banner(
                key,
                true,
                pawsh_core::global_i18n()
                    .msg(SftpKey::ErrorNotConnected)
                    .into_owned(),
            );
            return;
        };
        let name = local_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "upload".to_string());

        let (tid, cancel_token) = self.transfers.enqueue_for_instance(
            key,
            TransferDirection::Upload,
            name.clone(),
            local_path.clone(),
            remote_dest.clone(),
            is_directory,
            initial_size,
        );
        self.queue_expanded.store(true, Ordering::Release);
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let Some(_slot_guard) = shared.transfer_gate.acquire(&cancel_token).await else {
                shared.transfers.mark_cancelled(tid);
                record_transfer_history(
                    &shared,
                    key,
                    tid,
                    TransferHistoryStatus::Cancelled,
                    None,
                    None,
                    None,
                );
                shared.bump_revision();
                return;
            };
            shared.transfers.mark_running(tid);
            shared.bump_revision();

            let mut ctx = TransferExecContext {
                client,
                key,
                cancel: &cancel_token,
                shared: &shared,
                tid,
            };
            let res = upload_path_recursive(&mut ctx, &local_path, &remote_dest).await;

            match res {
                Ok(TransferOutcome::Transferred {
                    bytes,
                    resumed_from_offset,
                }) => {
                    shared.transfers.mark_completed(tid, bytes);
                    record_transfer_history(
                        &shared,
                        key,
                        tid,
                        TransferHistoryStatus::Completed,
                        None,
                        Some(bytes),
                        Some(resumed_from_offset),
                    );
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_uploaded(&name)),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Ok(TransferOutcome::Skipped) => {
                    shared.transfers.mark_skipped(tid);
                    record_transfer_history(
                        &shared,
                        key,
                        tid,
                        TransferHistoryStatus::Skipped,
                        None,
                        Some(0),
                        Some(0),
                    );
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_skipped(&name)),
                    );
                }
                Err(SftpError::Cancelled) => {
                    shared.transfers.mark_cancelled(tid);
                    record_transfer_history(
                        &shared,
                        key,
                        tid,
                        TransferHistoryStatus::Cancelled,
                        None,
                        None,
                        None,
                    );
                }
                Err(err) => {
                    let err_msg = format_sftp_error(&err);
                    shared.transfers.mark_failed(tid, err_msg.clone());
                    record_transfer_history(
                        &shared,
                        key,
                        tid,
                        TransferHistoryStatus::Failed,
                        Some(err_msg.clone()),
                        None,
                        None,
                    );
                    shared.set_banner(key, true, err_msg);
                }
            }
            if shared.transfers.active_count() == 0 {
                shared.conflicts.clear_batch_override(key);
            }
            shared.bump_revision();
        });
    }

    /// Downloads a remote file or directory recursively into the instance's active local directory.
    pub fn spawn_download(self: &Arc<Self>, key: SftpInstanceKey, entry: SftpDirEntry) {
        let (local_dir, showing_drives) = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return;
            };
            (pane.snap.local_dir.clone(), pane.snap.local_showing_drives)
        };
        if showing_drives {
            self.set_banner(
                key,
                true,
                pawsh_core::global_i18n()
                    .msg(SftpKey::ErrorSelectLocalFolder)
                    .into_owned(),
            );
            return;
        }
        self.spawn_download_to_dir(key, entry, local_dir);
    }

    /// Downloads a remote file or directory into an explicit `target_dir` through the bounded
    /// parallel transfer scheduler with automatic partial-offset resume and conflict evaluation.
    pub fn spawn_download_to_dir(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        entry: SftpDirEntry,
        target_dir: PathBuf,
    ) {
        let target_dir = normalize_local_path_buf(target_dir);
        if let Err(err) = validate_sftp_entry_name(&entry.name) {
            self.set_banner(key, true, format_sftp_error(&err));
            return;
        }
        let Some(client) = self.active_client(key) else {
            self.set_banner(
                key,
                true,
                pawsh_core::global_i18n()
                    .msg(SftpKey::ErrorNotConnected)
                    .into_owned(),
            );
            return;
        };

        let local_dest = target_dir.join(&entry.name);
        let is_dir = entry.metadata.is_dir();
        let (tid, cancel_token) = self.transfers.enqueue_for_instance(
            key,
            TransferDirection::Download,
            entry.name.clone(),
            local_dest.clone(),
            entry.path.clone(),
            is_dir,
            entry.metadata.size,
        );
        self.queue_expanded.store(true, Ordering::Release);
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let Some(_slot_guard) = shared.transfer_gate.acquire(&cancel_token).await else {
                shared.transfers.mark_cancelled(tid);
                record_transfer_history(
                    &shared,
                    key,
                    tid,
                    TransferHistoryStatus::Cancelled,
                    None,
                    None,
                    None,
                );
                shared.bump_revision();
                return;
            };
            if let Err(err) = tokio::fs::create_dir_all(&target_dir).await {
                let err_msg = err.to_string();
                shared.transfers.mark_failed(tid, err_msg.clone());
                record_transfer_history(
                    &shared,
                    key,
                    tid,
                    TransferHistoryStatus::Failed,
                    Some(err_msg.clone()),
                    None,
                    None,
                );
                shared.set_banner(key, true, err_msg);
                shared.bump_revision();
                return;
            }
            shared.transfers.mark_running(tid);
            shared.bump_revision();

            let mut ctx = TransferExecContext {
                client,
                key,
                cancel: &cancel_token,
                shared: &shared,
                tid,
            };
            let res = download_entry_recursive(&mut ctx, &entry, &local_dest).await;

            match res {
                Ok(TransferOutcome::Transferred {
                    bytes,
                    resumed_from_offset,
                }) => {
                    shared.transfers.mark_completed(tid, bytes);
                    record_transfer_history(
                        &shared,
                        key,
                        tid,
                        TransferHistoryStatus::Completed,
                        None,
                        Some(bytes),
                        Some(resumed_from_offset),
                    );
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_downloaded(&entry.name)),
                    );
                    shared.spawn_refresh_local(key);
                }
                Ok(TransferOutcome::Skipped) => {
                    shared.transfers.mark_skipped(tid);
                    record_transfer_history(
                        &shared,
                        key,
                        tid,
                        TransferHistoryStatus::Skipped,
                        None,
                        Some(0),
                        Some(0),
                    );
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_skipped(&entry.name)),
                    );
                }
                Err(SftpError::Cancelled) => {
                    shared.transfers.mark_cancelled(tid);
                    record_transfer_history(
                        &shared,
                        key,
                        tid,
                        TransferHistoryStatus::Cancelled,
                        None,
                        None,
                        None,
                    );
                }
                Err(err) => {
                    let err_msg = format_sftp_error(&err);
                    shared.transfers.mark_failed(tid, err_msg.clone());
                    record_transfer_history(
                        &shared,
                        key,
                        tid,
                        TransferHistoryStatus::Failed,
                        Some(err_msg.clone()),
                        None,
                        None,
                    );
                    shared.set_banner(key, true, err_msg);
                }
            }
            if shared.transfers.active_count() == 0 {
                shared.conflicts.clear_batch_override(key);
            }
            shared.bump_revision();
        });
    }

    /// Resumes an interrupted (`Cancelled` or `Failed`) upload or download through the bounded
    /// parallel scheduler with automatic verified partial-offset probing and history recording.
    pub fn spawn_resume_transfer(self: &Arc<Self>, id: TransferId) {
        let Some((item, cancel_token)) = self.transfers.prepare_resume(id) else {
            return;
        };
        let key = item.instance_key;
        let Some(client) = self.active_client(key) else {
            self.transfers.mark_failed(
                id,
                pawsh_core::global_i18n()
                    .msg(SftpKey::ErrorNotConnected)
                    .into_owned(),
            );
            self.bump_revision();
            return;
        };
        self.queue_expanded.store(true, Ordering::Release);
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let Some(_slot_guard) = shared.transfer_gate.acquire(&cancel_token).await else {
                shared.transfers.mark_cancelled(id);
                shared.bump_revision();
                return;
            };
            shared.transfers.mark_running(id);
            shared.bump_revision();

            let mut ctx = TransferExecContext {
                client,
                key,
                cancel: &cancel_token,
                shared: &shared,
                tid: id,
            };
            let res = execute_resumed_transfer(
                &mut ctx,
                item.direction,
                &item.local_path,
                &item.remote_path,
            )
            .await;

            match res {
                Ok(summary) => {
                    shared
                        .transfers
                        .set_resumed_from_offset(id, summary.resumed_from_offset);
                    shared.transfers.mark_completed(id, summary.total_bytes);
                    record_transfer_history(
                        &shared,
                        key,
                        id,
                        TransferHistoryStatus::Completed,
                        None,
                        Some(summary.total_bytes),
                        Some(summary.resumed_from_offset),
                    );
                    match item.direction {
                        TransferDirection::Upload => {
                            shared.set_banner(
                                key,
                                false,
                                pawsh_core::global_i18n()
                                    .fmt(SftpKey::notice_uploaded(&item.label)),
                            );
                            shared.spawn_refresh_remote(key);
                        }
                        TransferDirection::Download => {
                            shared.set_banner(
                                key,
                                false,
                                pawsh_core::global_i18n()
                                    .fmt(SftpKey::notice_downloaded(&item.label)),
                            );
                            shared.spawn_refresh_local(key);
                        }
                    }
                }
                Err(SftpError::Cancelled) => {
                    shared.transfers.mark_cancelled(id);
                    record_transfer_history(
                        &shared,
                        key,
                        id,
                        TransferHistoryStatus::Cancelled,
                        None,
                        None,
                        None,
                    );
                }
                Err(err) => {
                    let err_msg = format_sftp_error(&err);
                    shared.transfers.mark_failed(id, err_msg.clone());
                    record_transfer_history(
                        &shared,
                        key,
                        id,
                        TransferHistoryStatus::Failed,
                        Some(err_msg.clone()),
                        None,
                        None,
                    );
                    shared.set_banner(key, true, err_msg);
                }
            }
            shared.bump_revision();
        });
    }

    /// Re-enqueues a transfer from the persistent Transfer History log onto `key`.
    pub fn retry_transfer_history_entry(self: &Arc<Self>, key: SftpInstanceKey, entry_id: u64) {
        let Some(entry) = self.transfer_history.get(entry_id) else {
            return;
        };
        match entry.direction {
            TransferDirection::Upload => {
                self.spawn_upload_to_remote_path(
                    key,
                    entry.local_path,
                    entry.remote_path,
                    entry.is_directory,
                    entry.total_bytes,
                );
            }
            TransferDirection::Download => {
                let target_dir = entry
                    .local_path
                    .parent()
                    .map_or_else(|| self.ensure_instance(key).local_dir, Path::to_path_buf);
                let dir_entry = SftpDirEntry {
                    name: entry.file_name,
                    path: entry.remote_path,
                    longname: String::new(),
                    metadata: pawsh_ssh::SftpMetadata {
                        kind: if entry.is_directory {
                            SftpFileKind::Directory
                        } else {
                            SftpFileKind::File
                        },
                        size: entry.total_bytes,
                        permissions: 0o644,
                        uid: None,
                        gid: None,
                        mtime: None,
                        atime: None,
                    },
                };
                self.spawn_download_to_dir(key, dir_entry, target_dir);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::TransferHistoryStore;
    use crate::transfers::TransferStatus;
    use pawsh_core::SessionId;
    use pawsh_ssh::SshSessionRegistry;
    use pawsh_ssh::sftp::protocol::{
        FileAttributes, PacketReader, PacketWriter, SSH_FX_EOF, SSH_FX_NO_SUCH_FILE, SSH_FX_OK,
        SSH_FXF_CREAT, SSH_FXF_TRUNC, SSH_FXF_WRITE, SSH_FXP_ATTRS, SSH_FXP_CLOSE, SSH_FXP_DATA,
        SSH_FXP_HANDLE, SSH_FXP_INIT, SSH_FXP_LSTAT, SSH_FXP_OPEN, SSH_FXP_READ, SSH_FXP_STAT,
        SSH_FXP_STATUS, SSH_FXP_VERSION, SSH_FXP_WRITE, read_packet, write_packet,
    };
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Spawns a concurrent mock SFTP server that supports pipelined uploads/downloads,
    /// tracks active/peak concurrent open file handles, optionally delays each chunk, and
    /// optionally drops the transport stream after `drop_after_chunks` chunks to simulate
    /// mid-transfer connection drops.
    fn spawn_mock_transfer_server(
        srv_root: PathBuf,
        chunk_delay: Duration,
        drop_after_chunks: Option<usize>,
        active_handles: Arc<AtomicUsize>,
        peak_handles: Arc<AtomicUsize>,
    ) -> (tokio::io::DuplexStream, tokio::task::JoinHandle<()>) {
        let (client_io, server_io) = tokio::io::duplex(256 * 1024);
        let srv_task = tokio::spawn(async move {
            let status_pkt = |id: u32, code: u32, msg: &str| {
                let mut w = PacketWriter::new(SSH_FXP_STATUS);
                w.write_u32(id);
                w.write_u32(code);
                w.write_str(msg);
                w.write_str("en");
                w.finish()
            };
            let resolve = |p: &str| {
                let trimmed = p.trim_start_matches('/');
                if trimmed.is_empty() || trimmed == "." {
                    srv_root.clone()
                } else {
                    srv_root.join(trimmed)
                }
            };

            let (mut reader, mut writer) = tokio::io::split(server_io);
            let init = read_packet(&mut reader).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut writer, &ver.finish()).await.unwrap();

            let (reply_tx, mut reply_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(128);
            let writer_task = tokio::spawn(async move {
                while let Some(frame) = reply_rx.recv().await {
                    if write_packet(&mut writer, &frame).await.is_err() {
                        break;
                    }
                }
            });

            let handles: Arc<parking_lot::Mutex<HashMap<Vec<u8>, PathBuf>>> =
                Arc::new(parking_lot::Mutex::new(HashMap::new()));
            let mut next_h = 1u32;
            let mut chunks_processed = 0usize;

            while let Ok(pkt) = read_packet(&mut reader).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(id) = r.read_u32() else { break };
                match pkt.packet_type {
                    SSH_FXP_STAT | SSH_FXP_LSTAT => {
                        let p = r.read_str().unwrap_or_default();
                        let reply = match std::fs::metadata(resolve(&p)) {
                            Ok(meta) => {
                                let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                                w.write_u32(id);
                                w.write_attrs(&FileAttributes {
                                    size: Some(meta.len()),
                                    permissions: Some(0o100644),
                                    ..Default::default()
                                });
                                w.finish()
                            }
                            Err(e) => status_pkt(id, SSH_FX_NO_SUCH_FILE, &e.to_string()),
                        };
                        if reply_tx.send(reply).await.is_err() {
                            break;
                        }
                    }
                    SSH_FXP_OPEN => {
                        let p = r.read_str().unwrap_or_default();
                        let pflags = r.read_u32().unwrap_or(0);
                        let _ = r.read_attrs();
                        let path = resolve(&p);
                        let ok = if (pflags & SSH_FXF_WRITE) != 0 {
                            std::fs::OpenOptions::new()
                                .create((pflags & SSH_FXF_CREAT) != 0)
                                .write(true)
                                .truncate((pflags & SSH_FXF_TRUNC) != 0)
                                .open(&path)
                                .is_ok()
                        } else {
                            path.exists()
                        };
                        let reply = if ok {
                            let h = format!("h{next_h}").into_bytes();
                            next_h += 1;
                            handles.lock().insert(h.clone(), path);
                            let cur = active_handles.fetch_add(1, Ordering::AcqRel) + 1;
                            peak_handles.fetch_max(cur, Ordering::AcqRel);
                            let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                            w.write_u32(id);
                            w.write_bytes(&h);
                            w.finish()
                        } else {
                            status_pkt(id, SSH_FX_NO_SUCH_FILE, "not found")
                        };
                        if reply_tx.send(reply).await.is_err() {
                            break;
                        }
                    }
                    SSH_FXP_WRITE => {
                        let h = r.read_bytes().unwrap_or_default();
                        let offset = r.read_u64().unwrap_or(0);
                        let data = r.read_bytes().unwrap_or_default();
                        chunks_processed += 1;
                        let path_opt = handles.lock().get(&h).cloned();
                        let tx = reply_tx.clone();
                        let should_drop = drop_after_chunks.is_some_and(|n| chunks_processed > n);
                        if should_drop {
                            // Give the already-replied chunk(s) a brief moment to flush to the
                            // client before abruptly closing the stream mid-transfer.
                            tokio::time::sleep(Duration::from_millis(30)).await;
                            break;
                        }
                        if drop_after_chunks.is_some() {
                            // Write synchronously when testing deterministic mid-transfer drops
                            // so earlier chunks definitely land on disk before the drop!
                            let reply = if let Some(path) = path_opt {
                                use std::io::{Seek, SeekFrom, Write};
                                match std::fs::OpenOptions::new().write(true).open(path).and_then(
                                    |mut f| {
                                        f.seek(SeekFrom::Start(offset))?;
                                        f.write_all(&data)
                                    },
                                ) {
                                    Ok(()) => status_pkt(id, SSH_FX_OK, "ok"),
                                    Err(e) => status_pkt(id, 4, &e.to_string()),
                                }
                            } else {
                                status_pkt(id, 4, "bad handle")
                            };
                            if reply_tx.send(reply).await.is_err() {
                                break;
                            }
                        } else {
                            tokio::spawn(async move {
                                if !chunk_delay.is_zero() {
                                    tokio::time::sleep(chunk_delay).await;
                                }
                                let reply = if let Some(path) = path_opt {
                                    use std::io::{Seek, SeekFrom, Write};
                                    match std::fs::OpenOptions::new()
                                        .write(true)
                                        .open(path)
                                        .and_then(|mut f| {
                                            f.seek(SeekFrom::Start(offset))?;
                                            f.write_all(&data)
                                        }) {
                                        Ok(()) => status_pkt(id, SSH_FX_OK, "ok"),
                                        Err(e) => status_pkt(id, 4, &e.to_string()),
                                    }
                                } else {
                                    status_pkt(id, 4, "bad handle")
                                };
                                let _ = tx.send(reply).await;
                            });
                        }
                    }
                    SSH_FXP_READ => {
                        let h = r.read_bytes().unwrap_or_default();
                        let offset = r.read_u64().unwrap_or(0);
                        let req_len = r.read_u32().unwrap_or(0) as usize;
                        chunks_processed += 1;
                        if drop_after_chunks.is_some_and(|n| chunks_processed > n) {
                            tokio::time::sleep(Duration::from_millis(30)).await;
                            break;
                        }
                        let path_opt = handles.lock().get(&h).cloned();
                        let tx = reply_tx.clone();
                        if drop_after_chunks.is_some() {
                            let reply = if let Some(path) = path_opt {
                                use std::io::{Read, Seek, SeekFrom};
                                match std::fs::File::open(path).and_then(|mut f| {
                                    f.seek(SeekFrom::Start(offset))?;
                                    let mut buf = vec![0u8; req_len];
                                    let n = f.read(&mut buf)?;
                                    buf.truncate(n);
                                    Ok(buf)
                                }) {
                                    Ok(buf) if buf.is_empty() => status_pkt(id, SSH_FX_EOF, "eof"),
                                    Ok(buf) => {
                                        let mut w = PacketWriter::with_capacity(
                                            SSH_FXP_DATA,
                                            buf.len() + 8,
                                        );
                                        w.write_u32(id);
                                        w.write_bytes(&buf);
                                        w.finish()
                                    }
                                    Err(e) => status_pkt(id, 4, &e.to_string()),
                                }
                            } else {
                                status_pkt(id, 4, "bad handle")
                            };
                            if reply_tx.send(reply).await.is_err() {
                                break;
                            }
                        } else {
                            tokio::spawn(async move {
                                if !chunk_delay.is_zero() {
                                    tokio::time::sleep(chunk_delay).await;
                                }
                                let reply = if let Some(path) = path_opt {
                                    use std::io::{Read, Seek, SeekFrom};
                                    match std::fs::File::open(path).and_then(|mut f| {
                                        f.seek(SeekFrom::Start(offset))?;
                                        let mut buf = vec![0u8; req_len];
                                        let n = f.read(&mut buf)?;
                                        buf.truncate(n);
                                        Ok(buf)
                                    }) {
                                        Ok(buf) if buf.is_empty() => {
                                            status_pkt(id, SSH_FX_EOF, "eof")
                                        }
                                        Ok(buf) => {
                                            let mut w = PacketWriter::with_capacity(
                                                SSH_FXP_DATA,
                                                buf.len() + 8,
                                            );
                                            w.write_u32(id);
                                            w.write_bytes(&buf);
                                            w.finish()
                                        }
                                        Err(e) => status_pkt(id, 4, &e.to_string()),
                                    }
                                } else {
                                    status_pkt(id, 4, "bad handle")
                                };
                                let _ = tx.send(reply).await;
                            });
                        }
                    }
                    SSH_FXP_CLOSE => {
                        let h = r.read_bytes().unwrap_or_default();
                        if handles.lock().remove(&h).is_some() {
                            active_handles.fetch_sub(1, Ordering::AcqRel);
                        }
                        if reply_tx
                            .send(status_pkt(id, SSH_FX_OK, "ok"))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    _ => {
                        if reply_tx
                            .send(status_pkt(id, 8, "unsupported"))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
            drop(reply_tx);
            writer_task.abort();
        });
        (client_io, srv_task)
    }

    #[tokio::test]
    async fn parallel_scheduler_runs_exact_max_parallel_transfers_concurrently_and_records_history()
    {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "pawsh-sftp-parallel-{}-{nanos}",
            std::process::id()
        ));
        let remote_root = base.join("remote");
        let local_root = base.join("local");
        let hist_path = base.join("history.json");
        std::fs::create_dir_all(&remote_root).unwrap();
        std::fs::create_dir_all(&local_root).unwrap();

        let payload: Vec<u8> = (0usize..64 * 1024)
            .map(|i| u8::try_from((i * 7 + 5) % 251).unwrap())
            .collect();
        let mut local_files = Vec::new();
        for idx in 0..5usize {
            let p = local_root.join(format!("batch_{idx}.bin"));
            std::fs::write(&p, &payload).unwrap();
            local_files.push(p);
        }

        let active_handles = Arc::new(AtomicUsize::new(0));
        let peak_handles = Arc::new(AtomicUsize::new(0));
        let (client_io, srv_task) = spawn_mock_transfer_server(
            remote_root.clone(),
            Duration::from_millis(60),
            None,
            Arc::clone(&active_handles),
            Arc::clone(&peak_handles),
        );

        let client = SftpClient::from_stream(client_io).await.unwrap();
        let history = Arc::new(TransferHistoryStore::with_path(hist_path.clone()));
        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::clone(&history),
        ));
        shared.activate(None, None);
        shared.set_conflict_policy(pawsh_ssh::TransferConflictPolicy::Overwrite);
        shared.set_max_parallel_transfers(3);
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_with_client_for_test(
            key,
            SessionId::new(),
            "ops@parallel",
            "/",
            client,
        );

        // Enqueue 5 files with `max_parallel_transfers = 3`.
        for lf in &local_files {
            shared.spawn_upload(key, lf.clone());
        }

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if shared.transfers.active_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(shared.transfers.active_count(), 0);
        // Proves 3 transfers actually ran concurrently, and the 4th/5th never breached the cap of 3!
        assert_eq!(
            peak_handles.load(Ordering::Acquire),
            3,
            "expected exactly 3 concurrent transfers under max_parallel_transfers = 3"
        );

        for idx in 0..5usize {
            assert_eq!(
                std::fs::read(remote_root.join(format!("batch_{idx}.bin"))).unwrap(),
                payload
            );
        }

        // All 5 transfers were recorded in persistent Transfer History.
        let entries = history.snapshot();
        assert_eq!(entries.len(), 5);
        assert!(
            entries
                .iter()
                .all(|e| e.status == TransferHistoryStatus::Completed)
        );

        shared.disconnect_instance(key);
        srv_task.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn transient_disconnect_auto_resumes_upload_and_download_from_verified_partial_offset() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "pawsh-sftp-autoresume-{}-{nanos}",
            std::process::id()
        ));
        let remote_root = base.join("remote");
        let local_root = base.join("local");
        std::fs::create_dir_all(&remote_root).unwrap();
        std::fs::create_dir_all(&local_root).unwrap();

        // 96 KiB (3 x 32 KiB chunks) so dropping after chunk 1 leaves a verified 32 KiB partial file.
        let payload: Vec<u8> = (0usize..96 * 1024)
            .map(|i| u8::try_from((i * 19 + 11) % 251).unwrap())
            .collect();
        let local_src = local_root.join("resume_up.bin");
        std::fs::write(&local_src, &payload).unwrap();

        let history = Arc::new(TransferHistoryStore::in_memory());
        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::clone(&history),
        ));
        shared.activate(None, None);
        shared.set_conflict_policy(pawsh_ssh::TransferConflictPolicy::Overwrite);
        let key = SftpInstanceKey::BoundDrawer;
        let sid = SessionId::new();

        // Server 1 accepts 1 write chunk (32 KiB) then drops the stream!
        let (io1, srv1) = spawn_mock_transfer_server(
            remote_root.clone(),
            Duration::from_millis(5),
            Some(1),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        let client1 = SftpClient::from_stream(io1).await.unwrap();
        shared.set_bound_connected_with_client_for_test(key, sid, "ops@flaky", "/", client1);

        shared.spawn_upload(key, local_src);

        // Wait for the transfer to enter auto-resume after Server 1 drops, then install healthy Server 2.
        let wait_resume = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < wait_resume {
            let snap = shared.transfers.snapshot();
            if snap.iter().any(|i| i.retry_count >= 1) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let (io2, srv2) = spawn_mock_transfer_server(
            remote_root.clone(),
            Duration::from_millis(0),
            None,
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        let client2 = SftpClient::from_stream(io2).await.unwrap();
        shared.set_bound_connected_with_client_for_test(key, sid, "ops@flaky", "/", client2);

        let done_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < done_deadline {
            if shared.transfers.active_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert_eq!(shared.transfers.active_count(), 0);

        let items = shared.transfers.snapshot();
        assert_eq!(items[0].status, TransferStatus::Completed);
        assert!(items[0].was_resumed);
        assert!(items[0].resumed_from_offset > 0);
        assert_eq!(
            std::fs::read(remote_root.join("resume_up.bin")).unwrap(),
            payload
        );

        let hist = history.snapshot();
        assert_eq!(hist.len(), 1);
        assert!(hist[0].resumed);
        assert!(hist[0].resumed_from_offset > 0);

        // Now verify automatic resume on DOWNLOAD after mid-download disconnect!
        let (io3, srv3) = spawn_mock_transfer_server(
            remote_root.clone(),
            Duration::from_millis(5),
            Some(1),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        let client3 = SftpClient::from_stream(io3).await.unwrap();
        shared.set_bound_connected_with_client_for_test(key, sid, "ops@flaky", "/", client3);

        let dl_entry = SftpDirEntry {
            name: "resume_up.bin".to_string(),
            path: "/resume_up.bin".to_string(),
            longname: String::new(),
            metadata: pawsh_ssh::SftpMetadata {
                kind: SftpFileKind::File,
                size: payload.len() as u64,
                permissions: 0o644,
                uid: None,
                gid: None,
                mtime: None,
                atime: None,
            },
        };
        let dl_dir = local_root.join("dl");
        shared.spawn_download_to_dir(key, dl_entry, dl_dir.clone());

        let wait_dl_resume = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < wait_dl_resume {
            let snap = shared.transfers.snapshot();
            if snap
                .first()
                .is_some_and(|i| i.direction == TransferDirection::Download && i.retry_count >= 1)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let (io4, srv4) = spawn_mock_transfer_server(
            remote_root.clone(),
            Duration::from_millis(0),
            None,
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        let client4 = SftpClient::from_stream(io4).await.unwrap();
        shared.set_bound_connected_with_client_for_test(key, sid, "ops@flaky", "/", client4);

        let dl_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < dl_deadline {
            if shared.transfers.active_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert_eq!(shared.transfers.active_count(), 0);
        let dl_item = shared.transfers.snapshot()[0].clone();
        assert_eq!(dl_item.status, TransferStatus::Completed);
        assert!(dl_item.was_resumed);
        assert!(dl_item.resumed_from_offset > 0);
        assert_eq!(
            std::fs::read(dl_dir.join("resume_up.bin")).unwrap(),
            payload
        );

        shared.disconnect_instance(key);
        srv1.abort();
        srv2.abort();
        srv3.abort();
        srv4.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn spawn_upload_preserves_directory_flag_in_queue_and_history() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "pawsh-sftp-dir-meta-{}-{nanos}",
            std::process::id()
        ));
        let remote_root = base.join("remote");
        let local_root = base.join("local");
        let upload_dir = local_root.join("release_bundle");
        std::fs::create_dir_all(&remote_root).unwrap();
        std::fs::create_dir_all(&upload_dir).unwrap();

        let (client_io, srv_task) = spawn_mock_transfer_server(
            remote_root.clone(),
            Duration::from_millis(0),
            None,
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        let client = SftpClient::from_stream(client_io).await.unwrap();
        let history = Arc::new(TransferHistoryStore::in_memory());
        let shared = Arc::new(SftpSharedState::with_session_registry_and_history(
            Arc::new(SshSessionRegistry::new()),
            Arc::clone(&history),
        ));
        shared.activate(None, None);
        shared.set_max_parallel_transfers(1);
        let key = SftpInstanceKey::BoundDrawer;
        shared.set_bound_connected_with_client_for_test(
            key,
            SessionId::new(),
            "ops@dirtest",
            "/",
            client,
        );
        // Populate cached local_entries with the directory hint so `spawn_upload` uses it immediately.
        {
            let mut guard = shared.instances.write();
            let pane = guard.get_mut(&key).unwrap();
            pane.snap.local_dir = local_root.clone();
            pane.snap.local_entries = vec![LocalEntry {
                name: "release_bundle".to_string(),
                path: upload_dir.clone(),
                is_dir: true,
                size: 0,
                modified_secs: None,
            }];
        }

        // Hold the sole concurrency slot so the upload stays Queued and cancel it immediately,
        // verifying `is_directory` is preserved at enqueue time AND in Transfer History.
        let hold_cancel = TransferCancelToken::new();
        let slot_guard = shared.transfer_gate.acquire(&hold_cancel).await.unwrap();
        shared.spawn_upload(key, upload_dir.clone());

        let queued = shared.transfers.snapshot();
        assert_eq!(queued.len(), 1);
        assert!(
            queued[0].is_directory,
            "spawn_upload must preserve is_directory=true immediately at enqueue time"
        );
        let tid = queued[0].id;
        assert!(shared.transfers.cancel(tid));
        shared.transfer_gate.wake_waiters();
        drop(slot_guard);

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            if !history.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let hist = history.snapshot();
        assert_eq!(hist.len(), 1);
        assert!(
            hist[0].is_directory,
            "Transfer History must retain is_directory=true for directory uploads"
        );

        shared.disconnect_instance(key);
        srv_task.abort();
        let _ = std::fs::remove_dir_all(&base);
    }
}
