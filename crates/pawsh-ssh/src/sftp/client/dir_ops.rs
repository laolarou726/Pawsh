use crate::sftp::protocol::{
    EXT_POSIX_RENAME, FileAttributes, PacketWriter, SSH_FX_EOF, SSH_FXP_EXTENDED, SSH_FXP_LSTAT,
    SSH_FXP_MKDIR, SSH_FXP_READDIR, SSH_FXP_READLINK, SSH_FXP_REALPATH, SSH_FXP_REMOVE,
    SSH_FXP_RENAME, SSH_FXP_RMDIR, SSH_FXP_SETSTAT, SSH_FXP_STAT, SSH_FXP_STATUS,
};
use crate::sftp::{SftpDirEntry, SftpError, SftpMetadata, TransferCancelToken, join_remote_path};

use super::SftpClient;
use super::helpers::{
    expect_ok_status, parse_attrs_response, parse_name_response, parse_status_payload,
    sort_dir_entries, starts_with_ascii_case_insensitive, validate_sftp_entry_name,
};

impl SftpClient {
    pub async fn realpath(&self, path: &str) -> Result<String, SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("realpath", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_REALPATH);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        let entries = parse_name_response(&resp)?;
        entries
            .into_iter()
            .next()
            .map(|e| e.filename)
            .ok_or_else(|| SftpError::Protocol("SSH_FXP_REALPATH returned empty list".to_string()))
    }

    pub async fn stat(&self, path: &str) -> Result<SftpMetadata, SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("stat", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_STAT);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        let attrs = parse_attrs_response(&resp)?;
        Ok(SftpMetadata::from_attrs(&attrs, None))
    }

    pub async fn lstat(&self, path: &str) -> Result<SftpMetadata, SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("lstat", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_LSTAT);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        let attrs = parse_attrs_response(&resp)?;
        Ok(SftpMetadata::from_attrs(&attrs, None))
    }

    pub async fn readlink(&self, path: &str) -> Result<String, SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("readlink", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_READLINK);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        let entries = parse_name_response(&resp)?;
        entries
            .into_iter()
            .next()
            .map(|e| e.filename)
            .ok_or_else(|| SftpError::Protocol("SSH_FXP_READLINK returned empty list".to_string()))
    }

    /// Lists entries in remote directory `path`, excluding `.` and `..`, sorted directories-first.
    pub async fn ls(&self, path: &str) -> Result<Vec<SftpDirEntry>, SftpError> {
        let handle = self.opendir(path).await?;
        let mut out = Vec::new();
        let read_result: Result<(), SftpError> = async {
            loop {
                let t = self.transport();
                let timeout = self.request_timeout();
                let resp = t
                    .request("readdir", timeout, |id| {
                        let mut w = PacketWriter::new(SSH_FXP_READDIR);
                        w.write_u32(id);
                        w.write_bytes(&handle);
                        w.finish()
                    })
                    .await?;

                if resp.packet_type == SSH_FXP_STATUS {
                    let status = parse_status_payload(&resp.payload)?;
                    if status.code == SSH_FX_EOF {
                        break;
                    }
                    return Err(SftpError::Status {
                        code: status.code,
                        message: status.message,
                    });
                }

                for entry in parse_name_response(&resp)? {
                    if entry.filename == "." || entry.filename == ".." {
                        continue;
                    }
                    if let Err(err) = validate_sftp_entry_name(&entry.filename) {
                        tracing::warn!(
                            filename = %entry.filename,
                            %err,
                            "skipping unsafe SFTP directory entry name from server"
                        );
                        continue;
                    }
                    let metadata = SftpMetadata::from_attrs(&entry.attrs, Some(&entry.longname));
                    let full_path = join_remote_path(path, &entry.filename);
                    out.push(SftpDirEntry {
                        name: entry.filename,
                        path: full_path,
                        longname: entry.longname,
                        metadata,
                    });
                }
            }
            Ok(())
        }
        .await;

        self.close_handle_after(&handle, read_result.as_ref().err())
            .await;
        read_result?;

        sort_dir_entries(&mut out);

        Ok(out)
    }

    /// Streams directory entries from remote `path` with strict `max_entries` cap, optional hidden
    /// entry filtering, optional prefix filter, and cooperative cancellation.
    ///
    /// Returns `(entries, truncated)` where `truncated` is `true` if more matching entries existed
    /// beyond `max_entries`.
    pub async fn list_dir_bounded(
        &self,
        path: &str,
        max_entries: usize,
        include_hidden: bool,
        prefix_filter: Option<&str>,
        cancel: &TransferCancelToken,
    ) -> Result<(Vec<SftpDirEntry>, bool), SftpError> {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        if max_entries == 0 {
            return Ok((Vec::new(), true));
        }

        let handle = self.opendir(path).await?;
        let mut out = Vec::new();
        let mut truncated = false;

        let read_result: Result<(), SftpError> = async {
            loop {
                if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }
                let t = self.transport();
                let timeout = self.request_timeout();
                let resp = t
                    .request("readdir", timeout, |id| {
                        let mut w = PacketWriter::new(SSH_FXP_READDIR);
                        w.write_u32(id);
                        w.write_bytes(&handle);
                        w.finish()
                    })
                    .await?;

                if resp.packet_type == SSH_FXP_STATUS {
                    let status = parse_status_payload(&resp.payload)?;
                    if status.code == SSH_FX_EOF {
                        break;
                    }
                    return Err(SftpError::Status {
                        code: status.code,
                        message: status.message,
                    });
                }

                for entry in parse_name_response(&resp)? {
                    if cancel.is_cancelled() {
                        return Err(SftpError::Cancelled);
                    }
                    if entry.filename == "." || entry.filename == ".." {
                        continue;
                    }
                    if validate_sftp_entry_name(&entry.filename).is_err() {
                        continue;
                    }
                    if !include_hidden && entry.filename.starts_with('.') {
                        continue;
                    }
                    if let Some(pfx) = prefix_filter
                        && !starts_with_ascii_case_insensitive(&entry.filename, pfx)
                    {
                        continue;
                    }
                    if out.len() >= max_entries {
                        truncated = true;
                        return Ok(());
                    }
                    let metadata = SftpMetadata::from_attrs(&entry.attrs, Some(&entry.longname));
                    let full_path = join_remote_path(path, &entry.filename);
                    out.push(SftpDirEntry {
                        name: entry.filename,
                        path: full_path,
                        longname: entry.longname,
                        metadata,
                    });
                }
            }
            Ok(())
        }
        .await;

        self.close_handle_after(&handle, read_result.as_ref().err())
            .await;
        read_result?;

        sort_dir_entries(&mut out);

        Ok((out, truncated))
    }

    pub async fn mkdir(&self, path: &str, mode: Option<u32>) -> Result<(), SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let attrs = mode.map_or_default(FileAttributes::with_permissions);
        let resp = t
            .request("mkdir", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_MKDIR);
                w.write_u32(id);
                w.write_str(path);
                w.write_attrs(&attrs);
                w.finish()
            })
            .await?;
        expect_ok_status(&resp)
    }

    /// Atomically renames `old_path` to `new_path` using `posix-rename@openssh.com` when supported
    /// by the server, falling back cleanly to standard `SSH_FXP_RENAME`.
    pub async fn rename(&self, old_path: &str, new_path: &str) -> Result<(), SftpError> {
        let t = self.transport();
        let use_posix = t.server_version.supports_posix_rename();
        let timeout = self.request_timeout();
        let resp = t
            .request("rename", timeout, |id| {
                if use_posix {
                    let mut w = PacketWriter::new(SSH_FXP_EXTENDED);
                    w.write_u32(id);
                    w.write_str(EXT_POSIX_RENAME);
                    w.write_str(old_path);
                    w.write_str(new_path);
                    w.finish()
                } else {
                    let mut w = PacketWriter::new(SSH_FXP_RENAME);
                    w.write_u32(id);
                    w.write_str(old_path);
                    w.write_str(new_path);
                    w.finish()
                }
            })
            .await?;
        expect_ok_status(&resp)
    }

    pub async fn remove_file(&self, path: &str) -> Result<(), SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("remove", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_REMOVE);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        expect_ok_status(&resp)
    }

    pub async fn remove_dir(&self, path: &str) -> Result<(), SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("rmdir", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_RMDIR);
                w.write_u32(id);
                w.write_str(path);
                w.finish()
            })
            .await?;
        expect_ok_status(&resp)
    }

    /// Recursively removes a remote directory tree iteratively (safe against deep hierarchies).
    pub async fn remove_dir_all(&self, path: &str) -> Result<(), SftpError> {
        let meta = self.lstat(path).await?;
        if !meta.is_dir() {
            return self.remove_file(path).await;
        }

        // Post-order traversal stack: (dir_path, expanded)
        let mut stack: Vec<(String, bool)> = vec![(path.to_string(), false)];
        while let Some((curr, expanded)) = stack.pop() {
            if expanded {
                self.remove_dir(&curr).await?;
            } else {
                stack.push((curr.clone(), true));
                let entries = self.ls(&curr).await?;
                for entry in entries {
                    if entry.metadata.is_dir() {
                        stack.push((entry.path, false));
                    } else {
                        self.remove_file(&entry.path).await?;
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn set_permissions(&self, path: &str, mode: u32) -> Result<(), SftpError> {
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("setstat", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_SETSTAT);
                w.write_u32(id);
                w.write_str(path);
                w.write_attrs(&FileAttributes::with_permissions(mode & 0o7777));
                w.finish()
            })
            .await?;
        expect_ok_status(&resp)
    }

    /// Runs a bounded recursive remote filename and/or text content search over SFTP.
    pub async fn search(
        &self,
        options: &crate::sftp::search::RemoteSearchOptions,
        cancel: &TransferCancelToken,
    ) -> Result<crate::sftp::search::RemoteSearchReport, SftpError> {
        crate::sftp::search::search_remote(self, options, cancel).await
    }
}
