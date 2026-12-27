use crate::sftp::protocol::{
    FileAttributes, PacketWriter, SSH_FXF_CREAT, SSH_FXF_TRUNC, SSH_FXF_WRITE, SSH_FXP_WRITE,
};
use crate::sftp::{SftpError, TransferCancelToken, TransferProgress, join_remote_path};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::helpers::{
    ProgressThrottle, SftpUploadOp, build_sftp_upload_plan, expect_ok_status,
    is_offset_seek_rejected, is_remote_absolute, is_remote_root, normalize_remote_input,
    remote_parent_dir, trim_trailing_remote_slashes,
};
use super::transport::PendingRequest;
use super::{
    ResumableTransferResult, SFTP_CHUNK_SIZE, SFTP_PIPELINE_DEPTH, SftpClient, SftpTransferSummary,
};

impl SftpClient {
    /// Offset-resumable pipelined upload from `local_path` to `remote_path` with partial-size
    /// verification, progress callbacks, and cooperative cancellation.
    ///
    /// - When `resume_offset` is `None`, automatically probes `stat(remote_path)`:
    ///   - If remote length equals local length, returns `skipped: true` immediately.
    ///   - If `0 < remote_len < local_len`, opens without `SSH_FXF_TRUNC` and resumes writing at
    ///     `remote_len` with explicit SFTP write offsets.
    ///   - If remote is missing or larger than local, starts cleanly at offset `0`.
    /// - When `resume_offset` is `Some(offset)`, verifies `offset <= local_len` and
    ///   `offset <= remote_len` before seeking and resuming.
    pub async fn upload_file_resumable<F>(
        &self,
        local_path: &Path,
        remote_path: &str,
        resume_offset: Option<u64>,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<ResumableTransferResult, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let mut local_file = tokio::fs::File::open(local_path).await?;
        let total_bytes = local_file.metadata().await?.len();
        let item_label = local_path.file_name().map_or_else(
            || remote_path.to_string(),
            |n| n.to_string_lossy().into_owned(),
        );

        let remote_existing_size = match self.stat(remote_path).await {
            Ok(meta) if meta.is_file() => Some(meta.size),
            Ok(_) => {
                return Err(SftpError::Protocol(format!(
                    "remote destination '{remote_path}' exists and is not a regular file"
                )));
            }
            Err(err) if err.is_not_found() => None,
            Err(err) => return Err(err),
        };

        let start_offset = match resume_offset {
            Some(explicit) => {
                if explicit > total_bytes {
                    return Err(SftpError::Protocol(format!(
                        "resume offset {explicit} exceeds local file size {total_bytes}"
                    )));
                }
                if explicit > 0 {
                    let remote_len = remote_existing_size.ok_or_else(|| {
                        SftpError::Protocol(format!(
                            "cannot resume upload from offset {explicit}: remote file '{remote_path}' does not exist"
                        ))
                    })?;
                    if explicit > remote_len {
                        return Err(SftpError::Protocol(format!(
                            "partial-size verification failed: requested resume offset {explicit} exceeds remote partial size {remote_len}"
                        )));
                    }
                    if remote_len > total_bytes {
                        return Err(SftpError::Protocol(format!(
                            "partial-size verification failed: remote file size {remote_len} exceeds local file size {total_bytes}"
                        )));
                    }
                }
                explicit
            }
            None => match remote_existing_size {
                Some(remote_len) if remote_len == total_bytes && total_bytes > 0 => {
                    on_progress(TransferProgress {
                        bytes_transferred: total_bytes,
                        total_bytes,
                        current_item: item_label,
                        items_completed: 1,
                        items_total: 1,
                    });
                    return Ok(ResumableTransferResult {
                        bytes_transferred: 0,
                        resumed_from_offset: total_bytes,
                        total_bytes,
                        skipped: true,
                    });
                }
                Some(remote_len) if remote_len > 0 && remote_len < total_bytes => remote_len,
                _ => 0,
            },
        };

        if start_offset == total_bytes && total_bytes > 0 {
            on_progress(TransferProgress {
                bytes_transferred: total_bytes,
                total_bytes,
                current_item: item_label,
                items_completed: 1,
                items_total: 1,
            });
            return Ok(ResumableTransferResult {
                bytes_transferred: 0,
                resumed_from_offset: start_offset,
                total_bytes,
                skipped: true,
            });
        }

        // When auto-probing (`resume_offset.is_none()`) from a verified non-zero partial offset,
        // if the remote server rejects opening without `SSH_FXF_TRUNC` or rejects writing at a
        // non-zero offset (e.g. `SSH_FX_OP_UNSUPPORTED`, `SSH_FX_BAD_MESSAGE`, `SSH_FX_FAILURE`)
        // before any resumed bytes are acknowledged, fall back cleanly to a full transfer from 0
        // rather than failing or corrupting the file.
        let allow_offset_fallback = resume_offset.is_none() && start_offset > 0;
        let mut active_offset = start_offset;
        loop {
            if active_offset > 0 {
                local_file
                    .seek(std::io::SeekFrom::Start(active_offset))
                    .await?;
            } else {
                local_file.seek(std::io::SeekFrom::Start(0)).await?;
            }

            // Resume opens with WRITE | CREAT (NO TRUNCATE!) and writes explicit SFTP offsets.
            let pflags = if active_offset > 0 {
                SSH_FXF_WRITE | SSH_FXF_CREAT
            } else {
                SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC
            };
            let handle = match self
                .open_file(remote_path, pflags, FileAttributes::default())
                .await
            {
                Ok(h) => h,
                Err(ref err)
                    if allow_offset_fallback
                        && active_offset > 0
                        && is_offset_seek_rejected(err) =>
                {
                    tracing::warn!(
                        remote = %remote_path,
                        offset = active_offset,
                        %err,
                        "remote server rejected non-truncate resume open; falling back to full upload"
                    );
                    active_offset = 0;
                    continue;
                }
                Err(err) => return Err(err),
            };

            on_progress(TransferProgress {
                bytes_transferred: active_offset,
                total_bytes,
                current_item: item_label.clone(),
                items_completed: 0,
                items_total: 1,
            });
            let mut progress_throttle = ProgressThrottle::new(total_bytes, active_offset);

            let mut inflight: VecDeque<(u64, PendingRequest)> =
                VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
            let mut send_offset = active_offset;
            let mut acked_offset = active_offset;
            let mut buf = vec![0u8; SFTP_CHUNK_SIZE];

            let transfer_res: Result<(), SftpError> = async {
                loop {
                    if cancel.is_cancelled() {
                        return Err(SftpError::Cancelled);
                    }

                    let n = local_file.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }

                    let t = self.transport();
                    let timeout = self.request_timeout();
                    let req = t
                        .send_packet("write", timeout, |id| {
                            let mut w =
                                PacketWriter::with_capacity(SSH_FXP_WRITE, handle.len() + n + 24);
                            w.write_u32(id);
                            w.write_bytes(&handle);
                            w.write_u64(send_offset);
                            w.write_bytes(&buf[..n]);
                            w.finish()
                        })
                        .await?;
                    send_offset += n as u64;
                    inflight.push_back((n as u64, req));

                    // When resuming from a non-zero offset, verify the very first chunk write
                    // succeeds before filling the pipeline so an offset-rejection fallback stays clean.
                    let max_depth = if allow_offset_fallback
                        && active_offset > 0
                        && acked_offset == active_offset
                    {
                        1
                    } else {
                        SFTP_PIPELINE_DEPTH
                    };

                    if inflight.len() >= max_depth
                        && let Some((chunk_len, req)) = inflight.pop_front()
                    {
                        let pkt = req.recv("write", self.request_timeout()).await?;
                        expect_ok_status(&pkt)?;
                        acked_offset += chunk_len;
                        if progress_throttle.should_emit(acked_offset) {
                            on_progress(TransferProgress {
                                bytes_transferred: acked_offset,
                                total_bytes,
                                current_item: item_label.clone(),
                                items_completed: 0,
                                items_total: 1,
                            });
                        }
                    }
                }

                while let Some((chunk_len, req)) = inflight.pop_front() {
                    if cancel.is_cancelled() {
                        return Err(SftpError::Cancelled);
                    }
                    let pkt = req.recv("write", self.request_timeout()).await?;
                    expect_ok_status(&pkt)?;
                    acked_offset += chunk_len;
                    if progress_throttle.should_emit(acked_offset) {
                        on_progress(TransferProgress {
                            bytes_transferred: acked_offset,
                            total_bytes,
                            current_item: item_label.clone(),
                            items_completed: 0,
                            items_total: 1,
                        });
                    }
                }

                Ok(())
            }
            .await;

            self.close_handle_after(&handle, transfer_res.as_ref().err())
                .await;

            if let Err(ref err) = transfer_res
                && allow_offset_fallback
                && active_offset > 0
                && acked_offset == active_offset
                && is_offset_seek_rejected(err)
            {
                tracing::warn!(
                    remote = %remote_path,
                    offset = active_offset,
                    %err,
                    "remote server rejected offset write during resume; falling back to full upload"
                );
                active_offset = 0;
                continue;
            }
            transfer_res?;

            on_progress(TransferProgress {
                bytes_transferred: acked_offset,
                total_bytes: total_bytes.max(acked_offset),
                current_item: item_label,
                items_completed: 1,
                items_total: 1,
            });

            return Ok(ResumableTransferResult {
                bytes_transferred: acked_offset.saturating_sub(active_offset),
                resumed_from_offset: active_offset,
                total_bytes: total_bytes.max(acked_offset),
                skipped: false,
            });
        }
    }

    /// Pipelined upload from `local_path` to `remote_path` with progress callbacks & cancellation.
    pub async fn upload_file<F>(
        &self,
        local_path: &Path,
        remote_path: &str,
        cancel: &TransferCancelToken,
        on_progress: F,
    ) -> Result<u64, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        self.upload_file_with_attrs(
            local_path,
            remote_path,
            FileAttributes::default(),
            cancel,
            on_progress,
        )
        .await
    }

    async fn upload_file_with_attrs<F>(
        &self,
        local_path: &Path,
        remote_path: &str,
        attrs: FileAttributes,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<u64, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let mut local_file = tokio::fs::File::open(local_path).await?;
        let total_bytes = local_file.metadata().await?.len();
        let item_label = local_path.file_name().map_or_else(
            || remote_path.to_string(),
            |n| n.to_string_lossy().into_owned(),
        );

        let handle = self
            .open_file(
                remote_path,
                SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC,
                attrs,
            )
            .await?;

        on_progress(TransferProgress {
            bytes_transferred: 0,
            total_bytes,
            current_item: item_label.clone(),
            items_completed: 0,
            items_total: 1,
        });
        let mut progress_throttle = ProgressThrottle::new(total_bytes, 0);

        let mut inflight: VecDeque<(u64, PendingRequest)> =
            VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
        let mut send_offset = 0u64;
        let mut acked_bytes = 0u64;
        let mut buf = vec![0u8; SFTP_CHUNK_SIZE];

        let transfer_res: Result<(), SftpError> = async {
            loop {
                if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }

                let n = local_file.read(&mut buf).await?;
                if n == 0 {
                    break;
                }

                let t = self.transport();
                let timeout = self.request_timeout();
                let req = t
                    .send_packet("write", timeout, |id| {
                        let mut w =
                            PacketWriter::with_capacity(SSH_FXP_WRITE, handle.len() + n + 24);
                        w.write_u32(id);
                        w.write_bytes(&handle);
                        w.write_u64(send_offset);
                        w.write_bytes(&buf[..n]);
                        w.finish()
                    })
                    .await?;
                send_offset += n as u64;
                inflight.push_back((n as u64, req));

                if inflight.len() >= SFTP_PIPELINE_DEPTH
                    && let Some((chunk_len, req)) = inflight.pop_front()
                {
                    let pkt = req.recv("write", self.request_timeout()).await?;
                    expect_ok_status(&pkt)?;
                    acked_bytes += chunk_len;
                    if progress_throttle.should_emit(acked_bytes) {
                        on_progress(TransferProgress {
                            bytes_transferred: acked_bytes,
                            total_bytes,
                            current_item: item_label.clone(),
                            items_completed: 0,
                            items_total: 1,
                        });
                    }
                }
            }

            while let Some((chunk_len, req)) = inflight.pop_front() {
                if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }
                let pkt = req.recv("write", self.request_timeout()).await?;
                expect_ok_status(&pkt)?;
                acked_bytes += chunk_len;
                if progress_throttle.should_emit(acked_bytes) {
                    on_progress(TransferProgress {
                        bytes_transferred: acked_bytes,
                        total_bytes,
                        current_item: item_label.clone(),
                        items_completed: 0,
                        items_total: 1,
                    });
                }
            }

            Ok(())
        }
        .await;

        self.close_handle_after(&handle, transfer_res.as_ref().err())
            .await;
        transfer_res?;

        on_progress(TransferProgress {
            bytes_transferred: acked_bytes,
            total_bytes: total_bytes.max(acked_bytes),
            current_item: item_label,
            items_completed: 1,
            items_total: 1,
        });
        Ok(acked_bytes)
    }

    /// Resolves the remote target directory for drag-and-drop SFTP uploads.
    ///
    /// Prefers a trimmed non-empty `osc7_cwd`, otherwise `fallback_dir`, otherwise `"."`.
    /// Canonicalizes `"~"`, `"~/..."`, relative paths, and existing absolute paths via
    /// `SSH_FXP_REALPATH` without invoking a remote shell command.
    pub async fn resolve_target_directory(
        &self,
        osc7_cwd: Option<&str>,
        fallback_dir: &str,
    ) -> String {
        let candidate = osc7_cwd
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let fb = fallback_dir.trim();
                (!fb.is_empty()).then_some(fb)
            })
            .unwrap_or(".");
        self.resolve_remote_dir_path(candidate).await
    }

    async fn resolve_remote_dir_path(&self, raw: &str) -> String {
        let norm = normalize_remote_input(raw);
        if norm.is_empty() || norm == "." || norm == "~" {
            return self.realpath(".").await.unwrap_or_else(|_| ".".to_string());
        }
        if let Some(rest) = norm.strip_prefix("~/") {
            let home = self.realpath(".").await.unwrap_or_else(|_| ".".to_string());
            let rel = rest.trim_matches('/');
            if rel.is_empty() {
                return home;
            }
            let joined = join_remote_path(&home, rel);
            return self.realpath(&joined).await.unwrap_or(joined);
        }
        if !is_remote_absolute(&norm) {
            let home = self.realpath(".").await.unwrap_or_else(|_| ".".to_string());
            let rel = norm
                .strip_prefix("./")
                .unwrap_or(&norm)
                .trim_end_matches('/');
            if rel.is_empty() || rel == "." {
                return home;
            }
            let joined = join_remote_path(&home, rel);
            return self.realpath(&joined).await.unwrap_or(joined);
        }
        let clean = trim_trailing_remote_slashes(&norm);
        self.realpath(&clean).await.unwrap_or(clean)
    }

    async fn ensure_dir_all(
        &self,
        dir: &str,
        cancel: &TransferCancelToken,
    ) -> Result<(), SftpError> {
        let clean = trim_trailing_remote_slashes(&normalize_remote_input(dir));
        if clean.is_empty() || clean == "." || is_remote_root(&clean) {
            return Ok(());
        }
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        match self.stat(&clean).await {
            Ok(meta) if meta.is_dir() => return Ok(()),
            Ok(_) => {
                return Err(SftpError::Protocol(format!(
                    "remote destination '{clean}' exists and is not a directory"
                )));
            }
            Err(err) if err.is_not_found() => {}
            Err(err) => return Err(err),
        }

        let mut missing = vec![clean.clone()];
        let mut cursor = clean;
        while let Some(parent) = remote_parent_dir(&cursor) {
            if cancel.is_cancelled() {
                return Err(SftpError::Cancelled);
            }
            if is_remote_root(&parent) {
                break;
            }
            match self.stat(&parent).await {
                Ok(meta) if meta.is_dir() => break,
                Ok(_) => {
                    return Err(SftpError::Protocol(format!(
                        "remote destination ancestor '{parent}' exists and is not a directory"
                    )));
                }
                Err(err) if err.is_not_found() => {
                    missing.push(parent.clone());
                    cursor = parent;
                }
                Err(err) => return Err(err),
            }
        }

        for path in missing.into_iter().rev() {
            if cancel.is_cancelled() {
                return Err(SftpError::Cancelled);
            }
            match self.mkdir(&path, Some(0o755)).await {
                Ok(()) => {}
                Err(SftpError::Cancelled) => return Err(SftpError::Cancelled),
                Err(err) => {
                    if !self.stat(&path).await.is_ok_and(|m| m.is_dir()) {
                        return Err(err);
                    }
                }
            }
        }
        Ok(())
    }

    /// Recursively uploads one or more local files and/or directories into `remote_target_dir`
    /// over pipelined SFTP v3 with progress callbacks and cooperative cancellation.
    pub async fn upload_paths<F>(
        &self,
        local_paths: &[PathBuf],
        remote_target_dir: &str,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<SftpTransferSummary, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        if local_paths.is_empty() {
            return Ok(SftpTransferSummary {
                bytes_transferred: 0,
                files_transferred: 0,
                directories_created: 0,
            });
        }

        let paths_owned = local_paths.to_vec();
        let cancel_scan = cancel.clone();
        let plan =
            tokio::task::spawn_blocking(move || build_sftp_upload_plan(&paths_owned, &cancel_scan))
                .await
                .map_err(|err| SftpError::Protocol(format!("upload scan task failed: {err}")))??;

        let target_dir = self.resolve_remote_dir_path(remote_target_dir).await;
        self.ensure_dir_all(&target_dir, cancel).await?;

        let progress_items_total = if plan.total_files > 0 {
            plan.total_files
        } else {
            plan.total_dirs.max(1)
        };
        on_progress(TransferProgress {
            bytes_transferred: 0,
            total_bytes: plan.total_bytes,
            current_item: plan.first_item_name.clone(),
            items_completed: 0,
            items_total: progress_items_total,
        });

        let mut total_sent = 0u64;
        let mut files_done = 0usize;
        let mut directories_created = 0usize;
        let mut remote_stack = vec![target_dir];

        for op in &plan.ops {
            if cancel.is_cancelled() {
                return Err(SftpError::Cancelled);
            }
            match op {
                SftpUploadOp::EnterDir { name, mode } => {
                    let parent = remote_stack
                        .last()
                        .expect("remote_stack always retains target root");
                    let next = join_remote_path(parent, name);
                    match self.mkdir(&next, Some(*mode)).await {
                        Ok(()) => {}
                        Err(SftpError::Cancelled) => return Err(SftpError::Cancelled),
                        Err(err) => {
                            if !self.stat(&next).await.is_ok_and(|m| m.is_dir()) {
                                return Err(err);
                            }
                        }
                    }
                    directories_created += 1;
                    remote_stack.push(next);
                    if plan.total_files == 0 {
                        on_progress(TransferProgress {
                            bytes_transferred: 0,
                            total_bytes: 0,
                            current_item: name.clone(),
                            items_completed: directories_created,
                            items_total: progress_items_total,
                        });
                    }
                }
                SftpUploadOp::LeaveDir => {
                    if remote_stack.len() > 1 {
                        remote_stack.pop();
                    }
                }
                SftpUploadOp::File {
                    local_path,
                    name,
                    mode,
                    ..
                } => {
                    let parent = remote_stack
                        .last()
                        .expect("remote_stack always retains target root");
                    let remote_file = join_remote_path(parent, name);
                    let base_sent = total_sent;
                    let total_bytes = plan.total_bytes;
                    let item_name = name.clone();
                    #[cfg(unix)]
                    let attrs = FileAttributes::with_permissions(*mode);
                    #[cfg(not(unix))]
                    let attrs = {
                        let _ = mode;
                        FileAttributes::default()
                    };

                    let written = self
                        .upload_file_with_attrs(local_path, &remote_file, attrs, cancel, |p| {
                            on_progress(TransferProgress {
                                bytes_transferred: base_sent + p.bytes_transferred,
                                total_bytes: total_bytes.max(base_sent + p.bytes_transferred),
                                current_item: item_name.clone(),
                                items_completed: files_done,
                                items_total: progress_items_total,
                            });
                        })
                        .await?;
                    total_sent += written;
                    files_done += 1;
                    on_progress(TransferProgress {
                        bytes_transferred: total_sent,
                        total_bytes: total_bytes.max(total_sent),
                        current_item: name.clone(),
                        items_completed: files_done,
                        items_total: progress_items_total,
                    });
                }
            }
        }

        Ok(SftpTransferSummary {
            bytes_transferred: total_sent,
            files_transferred: files_done,
            directories_created,
        })
    }
}
