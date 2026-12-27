use crate::sftp::protocol::{
    FileAttributes, PacketWriter, SSH_FX_EOF, SSH_FXF_READ, SSH_FXP_READ, SSH_FXP_STATUS,
};
use crate::sftp::{SftpError, TransferCancelToken, TransferProgress};
use std::collections::VecDeque;
use std::path::Path;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use super::helpers::{
    ProgressThrottle, is_offset_seek_rejected, parse_data_response, parse_status_payload,
};
use super::transport::PendingRequest;
use super::{ResumableTransferResult, SFTP_CHUNK_SIZE, SFTP_PIPELINE_DEPTH, SftpClient};

impl SftpClient {
    /// Pipelined download from `remote_path` to `local_path` with progress callbacks & cancellation.
    pub async fn download_file<F>(
        &self,
        remote_path: &str,
        local_path: &Path,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<u64, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        type InflightRead = (u64, usize, PendingRequest);
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let total_bytes = match self.stat(remote_path).await {
            Ok(meta) => meta.size,
            Err(err @ (SftpError::Timeout { .. } | SftpError::Closed | SftpError::Cancelled)) => {
                return Err(err);
            }
            Err(_) => 0,
        };
        let item_label = remote_path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(remote_path)
            .to_string();

        let handle = self
            .open_file(remote_path, SSH_FXF_READ, FileAttributes::default())
            .await?;

        let mut local_file = tokio::fs::File::create(local_path).await?;
        on_progress(TransferProgress {
            bytes_transferred: 0,
            total_bytes,
            current_item: item_label.clone(),
            items_completed: 0,
            items_total: 1,
        });
        let mut progress_throttle = ProgressThrottle::new(total_bytes, 0);

        let mut inflight: VecDeque<InflightRead> = VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
        let mut next_req_offset = 0u64;
        let mut written_bytes = 0u64;
        let mut reached_eof = false;

        let transfer_res: Result<(), SftpError> = async {
            while !reached_eof || !inflight.is_empty() {
                if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }

                // Fill pipeline up to SFTP_PIPELINE_DEPTH.
                while !reached_eof && inflight.len() < SFTP_PIPELINE_DEPTH {
                    // If total_bytes is known and non-zero, avoid spamming past EOF by more than 1 probe.
                    if total_bytes > 0 && next_req_offset > total_bytes && !inflight.is_empty() {
                        break;
                    }
                    let t = self.transport();
                    let timeout = self.request_timeout();
                    let req = t
                        .send_packet("read", timeout, |id| {
                            let mut w = PacketWriter::new(SSH_FXP_READ);
                            w.write_u32(id);
                            w.write_bytes(&handle);
                            w.write_u64(next_req_offset);
                            w.write_u32(u32::try_from(SFTP_CHUNK_SIZE).unwrap_or(u32::MAX));
                            w.finish()
                        })
                        .await?;
                    inflight.push_back((next_req_offset, SFTP_CHUNK_SIZE, req));
                    next_req_offset += SFTP_CHUNK_SIZE as u64;
                }

                let Some((req_offset, req_len, req)) = inflight.pop_front() else {
                    break;
                };
                let pkt = req.recv("read", self.request_timeout()).await?;
                if pkt.packet_type == SSH_FXP_STATUS {
                    let status = parse_status_payload(&pkt.payload)?;
                    if status.code == SSH_FX_EOF {
                        reached_eof = true;
                        inflight.clear();
                        break;
                    }
                    return Err(SftpError::Status {
                        code: status.code,
                        message: status.message,
                    });
                }

                let data = parse_data_response(&pkt)?;
                if data.is_empty() {
                    reached_eof = true;
                    inflight.clear();
                    break;
                }

                // Sanity check sequentiality (protects against short reads mid-stream).
                if req_offset != written_bytes {
                    return Err(SftpError::Protocol(format!(
                        "SFTP read offset mismatch: expected {written_bytes}, got {req_offset}"
                    )));
                }

                local_file.write_all(data).await?;
                written_bytes += data.len() as u64;
                if progress_throttle.should_emit(written_bytes) {
                    on_progress(TransferProgress {
                        bytes_transferred: written_bytes,
                        total_bytes: total_bytes.max(written_bytes),
                        current_item: item_label.clone(),
                        items_completed: 0,
                        items_total: 1,
                    });
                }

                // If server returned a short chunk before EOF, discard speculative higher-offset
                // reads and resume sequentially from `written_bytes` to avoid leaving a gap.
                if data.len() < req_len {
                    inflight.clear();
                    next_req_offset = written_bytes;
                    if total_bytes > 0 && written_bytes >= total_bytes {
                        reached_eof = true;
                    }
                }
            }
            local_file.flush().await?;
            Ok(())
        }
        .await;

        self.close_handle_after(&handle, transfer_res.as_ref().err())
            .await;
        if let Err(err) = transfer_res {
            drop(local_file);
            if matches!(err, SftpError::Cancelled) {
                let _ = tokio::fs::remove_file(local_path).await;
            }
            return Err(err);
        }

        on_progress(TransferProgress {
            bytes_transferred: written_bytes,
            total_bytes: total_bytes.max(written_bytes),
            current_item: item_label,
            items_completed: 1,
            items_total: 1,
        });
        Ok(written_bytes)
    }

    /// Offset-resumable pipelined download from `remote_path` to `local_path` with partial-size
    /// verification, progress callbacks, and cooperative cancellation.
    ///
    /// Unlike [`Self::download_file`], cancelling a resumable download flushes and retains the
    /// partially downloaded local file so a subsequent call can resume cleanly from the verified offset.
    pub async fn download_file_resumable<F>(
        &self,
        remote_path: &str,
        local_path: &Path,
        resume_offset: Option<u64>,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<ResumableTransferResult, SftpError>
    where
        F: FnMut(TransferProgress),
    {
        type InflightRead = (u64, usize, PendingRequest);
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }

        let remote_meta = self.stat(remote_path).await?;
        let total_bytes = remote_meta.size;
        let item_label = remote_path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(remote_path)
            .to_string();

        let local_existing_size = match tokio::fs::metadata(local_path).await {
            Ok(meta) => Some(meta.len()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(SftpError::Io(err)),
        };

        let start_offset = match resume_offset {
            Some(explicit) => {
                if explicit > total_bytes {
                    return Err(SftpError::Protocol(format!(
                        "resume offset {explicit} exceeds remote file size {total_bytes}"
                    )));
                }
                if explicit > 0 {
                    let local_len = local_existing_size.ok_or_else(|| {
                        SftpError::Protocol(format!(
                            "cannot resume download from offset {explicit}: local file '{}' does not exist",
                            local_path.display()
                        ))
                    })?;
                    if explicit > local_len {
                        return Err(SftpError::Protocol(format!(
                            "partial-size verification failed: requested resume offset {explicit} exceeds local partial size {local_len}"
                        )));
                    }
                    if local_len > total_bytes {
                        return Err(SftpError::Protocol(format!(
                            "partial-size verification failed: local file size {local_len} exceeds remote file size {total_bytes}"
                        )));
                    }
                }
                explicit
            }
            None => match local_existing_size {
                Some(local_len) if local_len == total_bytes && total_bytes > 0 => {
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
                Some(local_len) if local_len > 0 && local_len < total_bytes => local_len,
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

        let allow_offset_fallback = resume_offset.is_none() && start_offset > 0;
        let mut active_offset = start_offset;
        loop {
            let handle = self
                .open_file(remote_path, SSH_FXF_READ, FileAttributes::default())
                .await?;

            let mut local_file = if active_offset > 0 {
                let mut f = tokio::fs::OpenOptions::new()
                    .write(true)
                    .open(local_path)
                    .await?;
                f.set_len(active_offset).await?;
                f.seek(std::io::SeekFrom::Start(active_offset)).await?;
                f
            } else {
                tokio::fs::File::create(local_path).await?
            };

            on_progress(TransferProgress {
                bytes_transferred: active_offset,
                total_bytes,
                current_item: item_label.clone(),
                items_completed: 0,
                items_total: 1,
            });
            let mut progress_throttle = ProgressThrottle::new(total_bytes, active_offset);

            let mut inflight: VecDeque<InflightRead> = VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
            let mut next_req_offset = active_offset;
            let mut written_offset = active_offset;
            let mut reached_eof = false;

            let transfer_res: Result<(), SftpError> = async {
                while !reached_eof || !inflight.is_empty() {
                    if cancel.is_cancelled() {
                        return Err(SftpError::Cancelled);
                    }

                    let max_depth = if allow_offset_fallback
                        && active_offset > 0
                        && written_offset == active_offset
                    {
                        1
                    } else {
                        SFTP_PIPELINE_DEPTH
                    };

                    while !reached_eof && inflight.len() < max_depth {
                        if total_bytes > 0 && next_req_offset > total_bytes && !inflight.is_empty()
                        {
                            break;
                        }
                        let t = self.transport();
                        let timeout = self.request_timeout();
                        let req = t
                            .send_packet("read", timeout, |id| {
                                let mut w = PacketWriter::new(SSH_FXP_READ);
                                w.write_u32(id);
                                w.write_bytes(&handle);
                                w.write_u64(next_req_offset);
                                w.write_u32(u32::try_from(SFTP_CHUNK_SIZE).unwrap_or(u32::MAX));
                                w.finish()
                            })
                            .await?;
                        inflight.push_back((next_req_offset, SFTP_CHUNK_SIZE, req));
                        next_req_offset += SFTP_CHUNK_SIZE as u64;
                    }

                    let Some((req_offset, req_len, req)) = inflight.pop_front() else {
                        break;
                    };
                    let pkt = req.recv("read", self.request_timeout()).await?;
                    if pkt.packet_type == SSH_FXP_STATUS {
                        let status = parse_status_payload(&pkt.payload)?;
                        if status.code == SSH_FX_EOF {
                            reached_eof = true;
                            inflight.clear();
                            break;
                        }
                        return Err(SftpError::Status {
                            code: status.code,
                            message: status.message,
                        });
                    }

                    let data = parse_data_response(&pkt)?;
                    if data.is_empty() {
                        reached_eof = true;
                        inflight.clear();
                        break;
                    }

                    if req_offset != written_offset {
                        return Err(SftpError::Protocol(format!(
                            "SFTP resumable read offset mismatch: expected {written_offset}, got {req_offset}"
                        )));
                    }

                    local_file.write_all(data).await?;
                    written_offset += data.len() as u64;
                    if progress_throttle.should_emit(written_offset) {
                        on_progress(TransferProgress {
                            bytes_transferred: written_offset,
                            total_bytes: total_bytes.max(written_offset),
                            current_item: item_label.clone(),
                            items_completed: 0,
                            items_total: 1,
                        });
                    }

                    if data.len() < req_len {
                        inflight.clear();
                        next_req_offset = written_offset;
                        if total_bytes > 0 && written_offset >= total_bytes {
                            reached_eof = true;
                        }
                    }
                }
                local_file.flush().await?;
                Ok(())
            }
            .await;

            if let Err(err) = local_file.flush().await {
                tracing::debug!(%err, "failed to flush partial local download file on cleanup");
            }
            drop(local_file);
            self.close_handle_after(&handle, transfer_res.as_ref().err())
                .await;

            if let Err(ref err) = transfer_res
                && allow_offset_fallback
                && active_offset > 0
                && written_offset == active_offset
                && is_offset_seek_rejected(err)
            {
                tracing::warn!(
                    remote = %remote_path,
                    offset = active_offset,
                    %err,
                    "remote server rejected offset read during resume; falling back to full download"
                );
                active_offset = 0;
                continue;
            }
            transfer_res?;

            on_progress(TransferProgress {
                bytes_transferred: written_offset,
                total_bytes: total_bytes.max(written_offset),
                current_item: item_label,
                items_completed: 1,
                items_total: 1,
            });

            return Ok(ResumableTransferResult {
                bytes_transferred: written_offset.saturating_sub(active_offset),
                resumed_from_offset: active_offset,
                total_bytes: total_bytes.max(written_offset),
                skipped: false,
            });
        }
    }
}
