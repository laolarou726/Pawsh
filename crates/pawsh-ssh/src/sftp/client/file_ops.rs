use crate::sftp::protocol::{
    FileAttributes, PacketWriter, SSH_FX_EOF, SSH_FXF_CREAT, SSH_FXF_READ, SSH_FXF_TRUNC,
    SSH_FXF_WRITE, SSH_FXP_READ, SSH_FXP_STATUS, SSH_FXP_WRITE,
};
use crate::sftp::{SftpError, TransferCancelToken};
use std::collections::VecDeque;

use super::helpers::{expect_ok_status, parse_data_response, parse_status_payload};
use super::transport::PendingRequest;
use super::{SFTP_CHUNK_SIZE, SFTP_PIPELINE_DEPTH, SftpClient};

impl SftpClient {
    /// Reads an entire remote file into memory up to `max_bytes` using pipelined SFTP reads.
    pub async fn read_file_bytes(
        &self,
        remote_path: &str,
        max_bytes: usize,
    ) -> Result<Vec<u8>, SftpError> {
        let handle = self
            .open_file(remote_path, SSH_FXF_READ, FileAttributes::default())
            .await?;
        let res = self
            .read_handle_bytes_pipelined(&handle, 0, max_bytes, None, None)
            .await;
        self.close_handle_after(&handle, res.as_ref().err()).await;
        res
    }

    /// Writes `bytes` to `remote_path` (creating or truncating) using pipelined SFTP writes.
    pub async fn write_file_bytes(&self, remote_path: &str, bytes: &[u8]) -> Result<(), SftpError> {
        self.write_file_bytes_with_attrs(remote_path, bytes, FileAttributes::default())
            .await
    }

    /// Writes `bytes` to `remote_path` (creating or truncating) with explicit [`FileAttributes`]
    /// using pipelined SFTP writes up to [`SFTP_PIPELINE_DEPTH`].
    pub async fn write_file_bytes_with_attrs(
        &self,
        remote_path: &str,
        bytes: &[u8],
        attrs: FileAttributes,
    ) -> Result<(), SftpError> {
        let handle = self
            .open_file(
                remote_path,
                SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC,
                attrs,
            )
            .await?;

        let mut inflight: VecDeque<PendingRequest> = VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
        let mut offset = 0u64;
        let res: Result<(), SftpError> = async {
            for chunk in bytes.chunks(SFTP_CHUNK_SIZE) {
                let t = self.transport();
                let timeout = self.request_timeout();
                let req = t
                    .send_packet("write", timeout, |id| {
                        let mut w = PacketWriter::with_capacity(
                            SSH_FXP_WRITE,
                            handle.len() + chunk.len() + 24,
                        );
                        w.write_u32(id);
                        w.write_bytes(&handle);
                        w.write_u64(offset);
                        w.write_bytes(chunk);
                        w.finish()
                    })
                    .await?;
                offset += chunk.len() as u64;
                inflight.push_back(req);

                if inflight.len() >= SFTP_PIPELINE_DEPTH
                    && let Some(req) = inflight.pop_front()
                {
                    let pkt = req.recv("write", self.request_timeout()).await?;
                    expect_ok_status(&pkt)?;
                }
            }

            while let Some(req) = inflight.pop_front() {
                let pkt = req.recv("write", self.request_timeout()).await?;
                expect_ok_status(&pkt)?;
            }
            Ok(())
        }
        .await;

        self.close_handle_after(&handle, res.as_ref().err()).await;
        res
    }

    /// Reads up to the last `max_bytes` of `remote_path` (seeking near EOF via `stat`), honoring
    /// cooperative cancellation. Ideal for bounded remote shell history or log tail inspection.
    pub async fn read_file_tail_bytes(
        &self,
        remote_path: &str,
        max_bytes: usize,
        cancel: &TransferCancelToken,
    ) -> Result<Vec<u8>, SftpError> {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        if max_bytes == 0 {
            return Ok(Vec::new());
        }

        let meta = self.stat(remote_path).await?;
        let start_offset = meta.size.saturating_sub(max_bytes as u64);
        let size_hint = meta.size.saturating_sub(start_offset).min(max_bytes as u64);

        let handle = self
            .open_file(remote_path, SSH_FXF_READ, FileAttributes::default())
            .await?;
        let res = self
            .read_handle_bytes_pipelined(
                &handle,
                start_offset,
                max_bytes,
                Some(size_hint),
                Some(cancel),
            )
            .await;
        self.close_handle_after(&handle, res.as_ref().err()).await;
        res
    }

    /// Pipelined in-memory read over an open SFTP file handle with adaptive short-read recovery.
    async fn read_handle_bytes_pipelined(
        &self,
        handle: &[u8],
        start_offset: u64,
        max_bytes: usize,
        size_hint: Option<u64>,
        cancel: Option<&TransferCancelToken>,
    ) -> Result<Vec<u8>, SftpError> {
        type InflightRead = (u64, usize, PendingRequest);

        if cancel.is_some_and(TransferCancelToken::is_cancelled) {
            return Err(SftpError::Cancelled);
        }
        if max_bytes == 0 {
            return Ok(Vec::new());
        }

        let prealloc = size_hint.map_or(0, |hint| {
            usize::try_from(hint)
                .unwrap_or(usize::MAX)
                .min(max_bytes)
                .min(SFTP_CHUNK_SIZE * SFTP_PIPELINE_DEPTH)
        });
        let mut out = Vec::with_capacity(prealloc);
        let mut inflight: VecDeque<InflightRead> = VecDeque::with_capacity(SFTP_PIPELINE_DEPTH);
        let mut next_req_offset = start_offset;
        let mut expected_offset = start_offset;
        let mut chunk_size = SFTP_CHUNK_SIZE;
        let mut pipeline_depth = match size_hint {
            Some(hint) if hint >= (SFTP_CHUNK_SIZE * 4) as u64 => SFTP_PIPELINE_DEPTH,
            _ => SFTP_PIPELINE_DEPTH.min(4),
        };

        while out.len() < max_bytes {
            if cancel.is_some_and(TransferCancelToken::is_cancelled) {
                return Err(SftpError::Cancelled);
            }

            while inflight.len() < pipeline_depth {
                let already_scheduled =
                    usize::try_from(next_req_offset - start_offset).unwrap_or(usize::MAX);
                let remaining_to_schedule = max_bytes.saturating_sub(already_scheduled);
                if remaining_to_schedule == 0 {
                    break;
                }
                let req_len = chunk_size.min(remaining_to_schedule);
                let t = self.transport();
                let timeout = self.request_timeout();
                let req = t
                    .send_packet("read", timeout, |id| {
                        let mut w = PacketWriter::new(SSH_FXP_READ);
                        w.write_u32(id);
                        w.write_bytes(handle);
                        w.write_u64(next_req_offset);
                        w.write_u32(u32::try_from(req_len).unwrap_or(u32::MAX));
                        w.finish()
                    })
                    .await?;
                inflight.push_back((next_req_offset, req_len, req));
                next_req_offset += req_len as u64;
            }

            let Some((req_offset, req_len, req)) = inflight.pop_front() else {
                break;
            };
            let pkt = req.recv("read", self.request_timeout()).await?;
            if pkt.packet_type == SSH_FXP_STATUS {
                let st = parse_status_payload(&pkt.payload)?;
                if st.code == SSH_FX_EOF {
                    inflight.clear();
                    break;
                }
                return Err(SftpError::Status {
                    code: st.code,
                    message: st.message,
                });
            }

            let data = parse_data_response(&pkt)?;
            if data.is_empty() {
                inflight.clear();
                break;
            }
            if req_offset != expected_offset {
                return Err(SftpError::Protocol(format!(
                    "SFTP read offset mismatch: expected {expected_offset}, got {req_offset}"
                )));
            }

            let max_take = max_bytes.saturating_sub(out.len());
            let usable = &data[..data.len().min(max_take)];
            out.extend_from_slice(usable);
            expected_offset += usable.len() as u64;

            if out.len() >= max_bytes {
                inflight.clear();
                break;
            }

            if usable.len() < req_len {
                // Short read may indicate EOF or a server-imposed read size cap: discard
                // speculative higher-offset reads and probe once sequentially from `expected_offset`.
                inflight.clear();
                next_req_offset = expected_offset;
                if usable.len() >= 4096 {
                    chunk_size = usable.len().min(SFTP_CHUNK_SIZE);
                }
                pipeline_depth = 1;
            } else {
                pipeline_depth = (pipeline_depth * 2).min(SFTP_PIPELINE_DEPTH);
            }
        }

        Ok(out)
    }
}
