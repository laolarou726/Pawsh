//! SFTP 2.0 extended remote filesystem operations:
//! - Symlink creation (`SSH_FXP_SYMLINK`) with documented OpenSSH operand order
//! - Ownership modification (`chown` via `SSH_FXP_SETSTAT` + `SSH_FILEXFER_ATTR_UIDGID`)
//! - Server-side remote copy (`copy-data` SFTP extension with strictly escaped SSH `exec` fallback)
//! - Server-side SHA-256 file hashing (`check-file-name` / `check-file-handle` / SSH `exec` fallback)

use crate::sftp::archive::escape_posix_arg;
use crate::sftp::client::{expect_ok_status, parse_status_payload};
use crate::sftp::protocol::{
    EXT_CHECK_FILE_HANDLE, EXT_CHECK_FILE_NAME, EXT_COPY_DATA, FileAttributes, PacketReader,
    PacketWriter, RawPacket, SSH_FX_EOF, SSH_FX_OP_UNSUPPORTED, SSH_FXF_CREAT, SSH_FXF_READ,
    SSH_FXF_TRUNC, SSH_FXF_WRITE, SSH_FXP_EXTENDED, SSH_FXP_EXTENDED_REPLY, SSH_FXP_SETSTAT,
    SSH_FXP_STATUS, SSH_FXP_SYMLINK,
};
use crate::sftp::remote_edit::encode_hex;
use crate::sftp::{SftpClient, SftpError, TransferCancelToken};
use std::time::Duration;

/// Chunk size per `copy-data` SFTP extension RPC (4 MiB) so multi-gigabyte server-side copies
/// support cooperative cancellation and never trigger per-request RPC timeouts.
pub const COPY_DATA_CHUNK_BYTES: u64 = 4 * 1024 * 1024;

/// Wire argument ordering for `SSH_FXP_SYMLINK` packets.
///
/// Per OpenSSH `PROTOCOL` §3.1 ("sftp: Reversal of arguments to SSH_FXP_SYMLINK"), OpenSSH's
/// `sftp-server` inadvertently reversed the two string arguments relative to
/// `draft-ietf-secsh-filexfer-02` §6.10, and retained that order for compatibility. Virtually all
/// production SFTP servers (OpenSSH, ProFTPD `mod_sftp`, Win32-OpenSSH, `russh-sftp`, Dropbear)
/// expect [`Self::OpenSsh`] (`target_path` first, `link_path` second).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SymlinkWireOrder {
    /// De-facto universal OpenSSH order: `string targetpath`, `string linkpath`.
    #[default]
    OpenSsh,
    /// Original `draft-ietf-secsh-filexfer-02` order: `string linkpath`, `string targetpath`.
    RfcDraft02,
}

/// Mechanism used to complete a server-side remote copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteCopyMethod {
    /// Pure SFTP `copy-data` extension (zero client data round-trip, no shell invocation).
    CopyDataExtension,
    /// Strictly POSIX-escaped SSH `exec` fallback (`cp -RP -- <src> <dst>`).
    SshExecFallback,
}

/// Summary returned by [`SftpClient::copy_remote`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteCopyOutcome {
    pub method: RemoteCopyMethod,
    pub bytes_copied: u64,
}

/// Mechanism used to compute a remote file's SHA-256 digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteHashMethod {
    CheckFileNameExtension,
    CheckFileHandleExtension,
    SshExecFallback,
}

/// Outcome of requesting a remote file's SHA-256 digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteHashOutcome {
    /// Successfully computed lowercase 64-character SHA-256 hex digest.
    Sha256 {
        hex: String,
        method: RemoteHashMethod,
    },
    /// Server does not support SFTP checksum extensions and no SSH `exec` SHA-256 tool is available.
    Unavailable(String),
}

/// Encodes an `SSH_FXP_SYMLINK` wire packet using the specified [`SymlinkWireOrder`].
pub fn encode_symlink_packet(
    req_id: u32,
    link_path: &str,
    target_path: &str,
    order: SymlinkWireOrder,
) -> Vec<u8> {
    let mut w = PacketWriter::new(SSH_FXP_SYMLINK);
    w.write_u32(req_id);
    match order {
        SymlinkWireOrder::OpenSsh => {
            w.write_str(target_path);
            w.write_str(link_path);
        }
        SymlinkWireOrder::RfcDraft02 => {
            w.write_str(link_path);
            w.write_str(target_path);
        }
    }
    w.finish()
}

/// Builds a strictly POSIX-escaped `cp -RP -- <src> <dst>` command for SSH `exec` copy fallback.
pub fn build_remote_copy_exec_command(src_path: &str, dst_path: &str) -> Result<String, SftpError> {
    let src = src_path.trim();
    let dst = dst_path.trim();
    if src.is_empty() || dst.is_empty() {
        return Err(SftpError::Protocol(
            "source and destination paths cannot be empty".to_string(),
        ));
    }
    let quoted_src = escape_posix_arg(src)?;
    let quoted_dst = escape_posix_arg(dst)?;
    Ok(format!("cp -RP -- {quoted_src} {quoted_dst}"))
}

/// Builds a strictly POSIX-escaped remote SHA-256 command passing `remote_path` as `$1` to `sh -c`.
pub fn build_remote_sha256_exec_command(remote_path: &str) -> Result<String, SftpError> {
    let path = remote_path.trim();
    if path.is_empty() {
        return Err(SftpError::Protocol(
            "remote path cannot be empty".to_string(),
        ));
    }
    let quoted_path = escape_posix_arg(path)?;
    Ok(format!(
        "sh -c 'if command -v sha256sum >/dev/null 2>&1; then sha256sum -- \"$1\"; elif command -v shasum >/dev/null 2>&1; then shasum -a 256 -- \"$1\"; elif command -v openssl >/dev/null 2>&1; then openssl dgst -sha256 -r -- \"$1\"; else exit 127; fi' _ {quoted_path}"
    ))
}

/// Parses the leading 64-character lowercase SHA-256 hex digest from `sha256sum`/`shasum`/`openssl` stdout.
pub fn parse_sha256_stdout(stdout: &str) -> Option<String> {
    let first_line = stdout.lines().next()?.trim();
    let token = first_line
        .split_whitespace()
        .next()?
        .trim_start_matches('\\');
    if token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(token.to_ascii_lowercase())
    } else {
        None
    }
}

fn parse_check_file_reply(resp: &RawPacket) -> Result<String, SftpError> {
    if resp.packet_type == SSH_FXP_STATUS {
        let st = parse_status_payload(&resp.payload)?;
        return Err(SftpError::Status {
            code: st.code,
            message: st.message,
        });
    }
    if resp.packet_type != SSH_FXP_EXTENDED_REPLY {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_EXTENDED_REPLY (201), got {}",
            resp.packet_type
        )));
    }
    let mut r = PacketReader::new(&resp.payload);
    let _req_id = r.read_u32()?;
    let alg = r.read_str()?;
    if !alg.eq_ignore_ascii_case("sha256") && !alg.eq_ignore_ascii_case("sha-256") {
        return Err(SftpError::Protocol(format!(
            "unexpected checksum algorithm '{alg}' returned by SFTP server"
        )));
    }
    let remaining = r.remaining();
    if remaining < 32 {
        return Err(SftpError::Protocol(format!(
            "truncated SHA-256 checksum payload: expected 32 bytes, got {remaining}"
        )));
    }
    // Per draft-ietf-secsh-filexfer-extensions-00 §3, hash bytes immediately follow the algorithm
    // string without an inner length prefix (some servers may include 1 block of 32 bytes).
    let start = resp.payload.len().saturating_sub(remaining);
    let digest = &resp.payload[start..start + 32];
    Ok(encode_hex(digest))
}

impl SftpClient {
    /// Creates a symbolic link at `link_path` pointing to `target_path` using `SSH_FXP_SYMLINK`.
    ///
    /// Uses [`SymlinkWireOrder::OpenSsh`] (`target_path` followed by `link_path`), matching
    /// OpenSSH `sftp-server` (`PROTOCOL` §3.1) and standard production SFTP daemons.
    pub async fn symlink(&self, link_path: &str, target_path: &str) -> Result<(), SftpError> {
        self.symlink_with_order(link_path, target_path, SymlinkWireOrder::OpenSsh)
            .await
    }

    /// Creates a symbolic link at `link_path` pointing to `target_path` with an explicit wire
    /// operand order ([`SymlinkWireOrder::OpenSsh`] or [`SymlinkWireOrder::RfcDraft02`]).
    pub async fn symlink_with_order(
        &self,
        link_path: &str,
        target_path: &str,
        order: SymlinkWireOrder,
    ) -> Result<(), SftpError> {
        let link = link_path.trim();
        let target = target_path.trim();
        if link.is_empty() || target.is_empty() {
            return Err(SftpError::Protocol(
                "symlink path and target path cannot be empty".to_string(),
            ));
        }
        if link.as_bytes().contains(&0) || target.as_bytes().contains(&0) {
            return Err(SftpError::Protocol(
                "symlink paths cannot contain NUL bytes".to_string(),
            ));
        }
        let t = self.transport();
        let timeout = self.request_timeout();
        let resp = t
            .request("symlink", timeout, |id| {
                encode_symlink_packet(id, link, target, order)
            })
            .await?;
        expect_ok_status(&resp)
    }

    /// Changes numeric owner (`uid`) and group (`gid`) of `path` via `SSH_FXP_SETSTAT` with
    /// `SSH_FILEXFER_ATTR_UIDGID`.
    pub async fn chown(&self, path: &str, uid: u32, gid: u32) -> Result<(), SftpError> {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return Err(SftpError::Protocol(
                "remote path cannot be empty".to_string(),
            ));
        }
        let t = self.transport();
        let timeout = self.request_timeout();
        let attrs = FileAttributes::with_uid_gid(uid, gid);
        let resp = t
            .request("chown", timeout, |id| {
                let mut w = PacketWriter::new(SSH_FXP_SETSTAT);
                w.write_u32(id);
                w.write_str(trimmed);
                w.write_attrs(&attrs);
                w.finish()
            })
            .await?;
        expect_ok_status(&resp)
    }

    /// Copies a remote file or directory from `src_path` to `dst_path` directly on the server.
    ///
    /// - When the server advertises the OpenSSH `copy-data` SFTP extension and `src_path` is a
    ///   regular file, copies directly via chunked `SSH_FXP_EXTENDED("copy-data")` RPCs.
    /// - Falls back cleanly to a strictly POSIX-escaped `cp -RP -- <src> <dst>` over SSH `exec`
    ///   for servers without `copy-data` or when copying directories/symlinks.
    /// - Returns a descriptive error if neither mechanism is available.
    pub async fn copy_remote(
        &self,
        src_path: &str,
        dst_path: &str,
        cancel: &TransferCancelToken,
    ) -> Result<RemoteCopyOutcome, SftpError> {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        let src = src_path.trim();
        let dst = dst_path.trim();
        if src.is_empty() || dst.is_empty() {
            return Err(SftpError::Protocol(
                "source and destination paths cannot be empty".to_string(),
            ));
        }
        if src == dst {
            return Err(SftpError::Protocol(
                "source and destination paths must be different".to_string(),
            ));
        }

        let src_meta = self.lstat(src).await?;
        if src_meta.is_file() && self.supports_copy_data() {
            match self
                .copy_file_via_copy_data_extension(
                    src,
                    dst,
                    src_meta.size,
                    src_meta.permissions,
                    cancel,
                )
                .await
            {
                Ok(bytes_copied) => {
                    return Ok(RemoteCopyOutcome {
                        method: RemoteCopyMethod::CopyDataExtension,
                        bytes_copied,
                    });
                }
                Err(SftpError::Status {
                    code: SSH_FX_OP_UNSUPPORTED,
                    ..
                }) => {
                    tracing::debug!(
                        src,
                        dst,
                        "SFTP server rejected advertised copy-data extension; falling back to SSH exec cp"
                    );
                }
                Err(err) => return Err(err),
            }
        }

        if let Some(live) = self.live_session() {
            if cancel.is_cancelled() {
                return Err(SftpError::Cancelled);
            }
            let cmd = build_remote_copy_exec_command(src, dst)?;
            let exec_timeout = self.request_timeout().max(Duration::from_secs(60));
            let out = live.exec_oneshot(&cmd, exec_timeout).await?;
            check_remote_copy_exec_output(&out)?;
            return Ok(RemoteCopyOutcome {
                method: RemoteCopyMethod::SshExecFallback,
                bytes_copied: if src_meta.is_file() { src_meta.size } else { 0 },
            });
        }

        if src_meta.is_dir() {
            Err(SftpError::Protocol(
                "server-side directory copy requires SSH exec channel support (not available on this SFTP-only connection)"
                    .to_string(),
            ))
        } else {
            Err(SftpError::Protocol(
                "server-side copy is unsupported: server does not advertise SFTP 'copy-data' and SSH exec is unavailable"
                    .to_string(),
            ))
        }
    }

    async fn copy_file_via_copy_data_extension(
        &self,
        src_path: &str,
        dst_path: &str,
        total_size: u64,
        permissions: u32,
        cancel: &TransferCancelToken,
    ) -> Result<u64, SftpError> {
        let src_handle = self
            .open_file(src_path, SSH_FXF_READ, FileAttributes::default())
            .await?;
        let dst_attrs = if permissions != 0 {
            FileAttributes::with_permissions(permissions & 0o7777)
        } else {
            FileAttributes::default()
        };
        let dst_handle = match self
            .open_file(
                dst_path,
                SSH_FXF_WRITE | SSH_FXF_CREAT | SSH_FXF_TRUNC,
                dst_attrs,
            )
            .await
        {
            Ok(h) => h,
            Err(err) => {
                self.close_handle_after(&src_handle, Some(&err)).await;
                return Err(err);
            }
        };

        let mut offset = 0u64;
        let copy_res: Result<(), SftpError> = async {
            while offset < total_size {
                if cancel.is_cancelled() {
                    return Err(SftpError::Cancelled);
                }
                let remaining = total_size.saturating_sub(offset);
                let chunk_len = remaining.min(COPY_DATA_CHUNK_BYTES);
                let t = self.transport();
                let timeout = self.request_timeout();
                let resp = t
                    .request("copy-data", timeout, |id| {
                        let mut w = PacketWriter::new(SSH_FXP_EXTENDED);
                        w.write_u32(id);
                        w.write_str(EXT_COPY_DATA);
                        w.write_bytes(&src_handle);
                        w.write_u64(offset);
                        w.write_u64(chunk_len);
                        w.write_bytes(&dst_handle);
                        w.write_u64(offset);
                        w.finish()
                    })
                    .await?;
                if resp.packet_type == SSH_FXP_STATUS {
                    let st = parse_status_payload(&resp.payload)?;
                    if st.code == SSH_FX_EOF {
                        break;
                    }
                    if st.code != crate::sftp::protocol::SSH_FX_OK {
                        return Err(SftpError::Status {
                            code: st.code,
                            message: st.message,
                        });
                    }
                } else {
                    expect_ok_status(&resp)?;
                }
                offset = offset.saturating_add(chunk_len);
            }
            Ok(())
        }
        .await;

        self.close_handle_after(&dst_handle, copy_res.as_ref().err())
            .await;
        self.close_handle_after(&src_handle, copy_res.as_ref().err())
            .await;
        copy_res?;
        Ok(offset)
    }

    /// Computes a remote file's SHA-256 digest without transferring file contents when supported:
    /// 1. `check-file-name` SFTP extension (when advertised)
    /// 2. `check-file-handle` SFTP extension (when advertised)
    /// 3. Strictly escaped SSH `exec` (`sha256sum` / `shasum -a 256` / `openssl dgst -sha256`)
    /// 4. Returns [`RemoteHashOutcome::Unavailable`] gracefully if none are available.
    pub async fn hash_remote_file_sha256(
        &self,
        remote_path: &str,
    ) -> Result<RemoteHashOutcome, SftpError> {
        let path = remote_path.trim();
        if path.is_empty() {
            return Err(SftpError::Protocol(
                "remote path cannot be empty".to_string(),
            ));
        }

        if self.supports_check_file_name() {
            let t = self.transport();
            let timeout = self.request_timeout();
            let resp = t
                .request("check-file-name", timeout, |id| {
                    let mut w = PacketWriter::new(SSH_FXP_EXTENDED);
                    w.write_u32(id);
                    w.write_str(EXT_CHECK_FILE_NAME);
                    w.write_str(path);
                    w.write_str("sha256");
                    w.write_u64(0); // start-offset
                    w.write_u64(0); // length (0 = entire file)
                    w.write_u32(0); // block-size (0 = whole-file digest)
                    w.finish()
                })
                .await?;
            match parse_check_file_reply(&resp) {
                Ok(hex) => {
                    return Ok(RemoteHashOutcome::Sha256 {
                        hex,
                        method: RemoteHashMethod::CheckFileNameExtension,
                    });
                }
                Err(SftpError::Status {
                    code: SSH_FX_OP_UNSUPPORTED,
                    ..
                }) => {}
                Err(err) => return Err(err),
            }
        }

        if self.supports_check_file_handle() {
            let handle = self
                .open_file(path, SSH_FXF_READ, FileAttributes::default())
                .await?;
            let t = self.transport();
            let timeout = self.request_timeout();
            let resp_res = t
                .request("check-file-handle", timeout, |id| {
                    let mut w = PacketWriter::new(SSH_FXP_EXTENDED);
                    w.write_u32(id);
                    w.write_str(EXT_CHECK_FILE_HANDLE);
                    w.write_bytes(&handle);
                    w.write_str("sha256");
                    w.write_u64(0);
                    w.write_u64(0);
                    w.write_u32(0);
                    w.finish()
                })
                .await;
            self.close_handle_after(&handle, resp_res.as_ref().err())
                .await;
            let resp = resp_res?;
            match parse_check_file_reply(&resp) {
                Ok(hex) => {
                    return Ok(RemoteHashOutcome::Sha256 {
                        hex,
                        method: RemoteHashMethod::CheckFileHandleExtension,
                    });
                }
                Err(SftpError::Status {
                    code: SSH_FX_OP_UNSUPPORTED,
                    ..
                }) => {}
                Err(err) => return Err(err),
            }
        }

        if let Some(live) = self.live_session() {
            let cmd = build_remote_sha256_exec_command(path)?;
            let exec_timeout = self.request_timeout();
            match live.exec_oneshot(&cmd, exec_timeout).await {
                Ok(out) => return Ok(evaluate_remote_sha256_exec_output(&out)),
                Err(err) => {
                    return Ok(RemoteHashOutcome::Unavailable(format!(
                        "SSH exec checksum unavailable: {err}"
                    )));
                }
            }
        }

        Ok(RemoteHashOutcome::Unavailable(
            "server does not advertise check-file extensions and SSH exec is unavailable"
                .to_string(),
        ))
    }
}

fn check_remote_copy_exec_output(out: &crate::session::ExecOutput) -> Result<(), SftpError> {
    match out.exit_status {
        Some(0) => Ok(()),
        Some(exit_code) => {
            let stderr = out.stderr_lossy().trim().to_string();
            let detail = if stderr.is_empty() {
                format!("remote copy command exited with status {exit_code}")
            } else {
                stderr
            };
            Err(SftpError::Protocol(detail))
        }
        None => {
            let stderr = out.stderr_lossy().trim().to_string();
            let detail = if stderr.is_empty() {
                "remote copy command terminated without an exit status (signal or interrupted channel)"
                    .to_string()
            } else {
                format!("remote copy command terminated without an exit status: {stderr}")
            };
            Err(SftpError::Protocol(detail))
        }
    }
}

fn evaluate_remote_sha256_exec_output(out: &crate::session::ExecOutput) -> RemoteHashOutcome {
    match out.exit_status {
        Some(0) => {
            if let Some(hex) = parse_sha256_stdout(&out.stdout_lossy()) {
                RemoteHashOutcome::Sha256 {
                    hex,
                    method: RemoteHashMethod::SshExecFallback,
                }
            } else {
                RemoteHashOutcome::Unavailable(
                    "remote checksum output could not be parsed as SHA-256".to_string(),
                )
            }
        }
        Some(code) => RemoteHashOutcome::Unavailable(format!(
            "remote SHA-256 command unavailable (exit {code})"
        )),
        None => RemoteHashOutcome::Unavailable(
            "remote SHA-256 command terminated without an exit status".to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sftp::protocol::{
        SSH_FILEXFER_ATTR_UIDGID, SSH_FX_NO_SUCH_FILE, SSH_FX_OK, SSH_FXP_ATTRS, SSH_FXP_CLOSE,
        SSH_FXP_HANDLE, SSH_FXP_INIT, SSH_FXP_LSTAT, SSH_FXP_NAME, SSH_FXP_OPEN, SSH_FXP_READLINK,
        SSH_FXP_STAT, SSH_FXP_VERSION, read_packet, write_packet,
    };
    use crate::sftp::remote_edit::compute_sha256;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn symlink_packet_encoding_supports_openssh_and_rfc_orders() {
        let openssh_pkt = encode_symlink_packet(
            7,
            "/var/www/current",
            "/var/www/release-42",
            SymlinkWireOrder::OpenSsh,
        );
        assert_eq!(openssh_pkt[4], SSH_FXP_SYMLINK);
        let mut r = PacketReader::new(&openssh_pkt[5..]);
        assert_eq!(r.read_u32().unwrap(), 7);
        assert_eq!(r.read_str().unwrap(), "/var/www/release-42");
        assert_eq!(r.read_str().unwrap(), "/var/www/current");

        let rfc_pkt = encode_symlink_packet(
            8,
            "/var/www/current",
            "/var/www/release-42",
            SymlinkWireOrder::RfcDraft02,
        );
        let mut r2 = PacketReader::new(&rfc_pkt[5..]);
        assert_eq!(r2.read_u32().unwrap(), 8);
        assert_eq!(r2.read_str().unwrap(), "/var/www/current");
        assert_eq!(r2.read_str().unwrap(), "/var/www/release-42");
    }

    #[test]
    fn copy_and_sha256_exec_command_builders_escape_hostile_paths_and_parse_hashes() {
        let cmd = build_remote_copy_exec_command("/tmp/a'b $(id)", "/tmp/c ; rm -rf /").unwrap();
        assert_eq!(cmd, "cp -RP -- '/tmp/a'\\''b $(id)' '/tmp/c ; rm -rf /'");

        let hash_cmd = build_remote_sha256_exec_command("/tmp/$(whoami)'file").unwrap();
        assert!(hash_cmd.ends_with(" _ '/tmp/$(whoami)'\\''file'"));

        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(
            parse_sha256_stdout(&format!("{digest}  /tmp/abc.txt\n")).as_deref(),
            Some(digest)
        );
        assert_eq!(
            parse_sha256_stdout(&format!("\\{digest} *file with spaces.bin\n")).as_deref(),
            Some(digest)
        );
        assert_eq!(
            parse_sha256_stdout(&format!("{}  file\n", digest.to_ascii_uppercase())).as_deref(),
            Some(digest)
        );
        assert_eq!(parse_sha256_stdout("not-a-hash file"), None);
    }

    #[tokio::test]
    async fn mock_sftp_roundtrips_symlink_chown_copy_data_and_check_file_extensions() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("pawsh-sftp-ops-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let src_payload: Vec<u8> = (0usize..100_000)
            .map(|i| u8::try_from(i % 251).unwrap())
            .collect();
        std::fs::write(root.join("origin.bin"), &src_payload).unwrap();

        let (client_stream, mut server_stream) = tokio::io::duplex(256 * 1024);
        let srv_root = root.clone();
        let copy_data_calls = Arc::new(AtomicUsize::new(0));
        let copy_data_calls_srv = Arc::clone(&copy_data_calls);
        let recorded_chown = Arc::new(parking_lot::Mutex::new(None::<(String, u32, u32)>));
        let recorded_chown_srv = Arc::clone(&recorded_chown);
        let recorded_symlinks = Arc::new(parking_lot::Mutex::new(HashMap::<String, String>::new()));
        let recorded_symlinks_srv = Arc::clone(&recorded_symlinks);

        let srv_task = tokio::spawn(async move {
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
            ver.write_str(EXT_COPY_DATA);
            ver.write_str("1");
            ver.write_str(EXT_CHECK_FILE_NAME);
            ver.write_str("1");
            ver.write_str(EXT_CHECK_FILE_HANDLE);
            ver.write_str("1");
            write_packet(&mut server_stream, &ver.finish())
                .await
                .unwrap();

            let resolve = |p: &str| srv_root.join(p.trim_start_matches('/'));
            let mut handles: HashMap<Vec<u8>, PathBuf> = HashMap::new();
            let mut next_h = 1u32;

            while let Ok(pkt) = read_packet(&mut server_stream).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(req_id) = r.read_u32() else { break };
                let reply = match pkt.packet_type {
                    SSH_FXP_SYMLINK => {
                        // OpenSSH server reads target_path first, link_path second!
                        let target = r.read_str().unwrap_or_default();
                        let link = r.read_str().unwrap_or_default();
                        recorded_symlinks_srv.lock().insert(link, target);
                        status_pkt(req_id, SSH_FX_OK, "ok")
                    }
                    SSH_FXP_READLINK => {
                        let link = r.read_str().unwrap_or_default();
                        let target_opt = recorded_symlinks_srv.lock().get(&link).cloned();
                        if let Some(target) = target_opt {
                            let mut w = PacketWriter::new(SSH_FXP_NAME);
                            w.write_u32(req_id);
                            w.write_u32(1);
                            w.write_str(&target);
                            w.write_str(&target);
                            w.write_attrs(&FileAttributes::default());
                            w.finish()
                        } else {
                            status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "no such link")
                        }
                    }
                    SSH_FXP_SETSTAT => {
                        let path = r.read_str().unwrap_or_default();
                        let flags_pos = pkt.payload.len() - r.remaining();
                        let raw_flags = u32::from_be_bytes([
                            pkt.payload[flags_pos],
                            pkt.payload[flags_pos + 1],
                            pkt.payload[flags_pos + 2],
                            pkt.payload[flags_pos + 3],
                        ]);
                        let attrs = r.read_attrs().unwrap_or_default();
                        if (raw_flags & SSH_FILEXFER_ATTR_UIDGID) != 0
                            && let (Some(uid), Some(gid)) = (attrs.uid, attrs.gid)
                        {
                            *recorded_chown_srv.lock() = Some((path, uid, gid));
                        }
                        status_pkt(req_id, SSH_FX_OK, "ok")
                    }
                    SSH_FXP_STAT | SSH_FXP_LSTAT => {
                        let p = r.read_str().unwrap_or_default();
                        match std::fs::metadata(resolve(&p)) {
                            Ok(meta) => {
                                let mode = if meta.is_dir() { 0o040755 } else { 0o100644 };
                                let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                                w.write_u32(req_id);
                                w.write_attrs(&FileAttributes {
                                    size: Some(meta.len()),
                                    permissions: Some(mode),
                                    ..Default::default()
                                });
                                w.finish()
                            }
                            Err(_) => status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "not found"),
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
                        if ok {
                            let h = next_h.to_be_bytes().to_vec();
                            next_h += 1;
                            handles.insert(h.clone(), path);
                            let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                            w.write_u32(req_id);
                            w.write_bytes(&h);
                            w.finish()
                        } else {
                            status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "not found")
                        }
                    }
                    SSH_FXP_CLOSE => {
                        let h = r.read_bytes().unwrap_or_default();
                        handles.remove(&h);
                        status_pkt(req_id, SSH_FX_OK, "ok")
                    }
                    SSH_FXP_EXTENDED => {
                        let ext = r.read_str().unwrap_or_default();
                        match ext.as_str() {
                            EXT_COPY_DATA => {
                                copy_data_calls_srv.fetch_add(1, Ordering::Relaxed);
                                let src_h = r.read_bytes().unwrap_or_default();
                                let src_off = r.read_u64().unwrap_or(0);
                                let len = r.read_u64().unwrap_or(0);
                                let dst_h = r.read_bytes().unwrap_or_default();
                                let dst_off = r.read_u64().unwrap_or(0);
                                if let (Some(src_p), Some(dst_p)) =
                                    (handles.get(&src_h), handles.get(&dst_h))
                                {
                                    use std::io::{Read, Seek, SeekFrom, Write};
                                    let res = (|| -> std::io::Result<()> {
                                        let mut sf = std::fs::File::open(src_p)?;
                                        sf.seek(SeekFrom::Start(src_off))?;
                                        let to_read = usize::try_from(len).unwrap_or(0);
                                        let mut buf = vec![0u8; to_read];
                                        sf.read_exact(&mut buf)?;
                                        let mut df =
                                            std::fs::OpenOptions::new().write(true).open(dst_p)?;
                                        df.seek(SeekFrom::Start(dst_off))?;
                                        df.write_all(&buf)?;
                                        Ok(())
                                    })();
                                    match res {
                                        Ok(()) => status_pkt(req_id, SSH_FX_OK, "ok"),
                                        Err(e) => status_pkt(req_id, 4, &e.to_string()),
                                    }
                                } else {
                                    status_pkt(req_id, 4, "bad handle")
                                }
                            }
                            EXT_CHECK_FILE_NAME => {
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
                                        // Raw 32-byte digest payload without length prefix.
                                        let mut framed = w.finish();
                                        framed.extend_from_slice(&digest);
                                        let body_len =
                                            u32::try_from(framed.len() - 4).unwrap_or(u32::MAX);
                                        framed[..4].copy_from_slice(&body_len.to_be_bytes());
                                        framed
                                    }
                                    Err(_) => status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "not found"),
                                }
                            }
                            _ => status_pkt(req_id, SSH_FX_OP_UNSUPPORTED, "unsupported"),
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
        assert!(client.supports_copy_data());
        assert!(client.supports_check_file_name());
        assert!(client.supports_check_file_handle());

        // 1. Symlink round-trip (OpenSSH order)
        client.symlink("/latest.bin", "/origin.bin").await.unwrap();
        assert_eq!(client.readlink("/latest.bin").await.unwrap(), "/origin.bin");

        // 2. chown SETSTAT UIDGID round-trip
        client.chown("/origin.bin", 1001, 2002).await.unwrap();
        assert_eq!(
            *recorded_chown.lock(),
            Some(("/origin.bin".to_string(), 1001, 2002))
        );

        // 3. Server-side copy via copy-data extension
        let cancel = TransferCancelToken::new();
        let outcome = client
            .copy_remote("/origin.bin", "/cloned.bin", &cancel)
            .await
            .unwrap();
        assert_eq!(outcome.method, RemoteCopyMethod::CopyDataExtension);
        assert_eq!(outcome.bytes_copied, src_payload.len() as u64);
        assert_eq!(copy_data_calls.load(Ordering::Relaxed), 1);
        assert_eq!(std::fs::read(root.join("cloned.bin")).unwrap(), src_payload);

        // 4. Remote SHA-256 via check-file-name extension
        let expected_hex = encode_hex(&compute_sha256(&src_payload));
        let hash_res = client.hash_remote_file_sha256("/cloned.bin").await.unwrap();
        assert_eq!(
            hash_res,
            RemoteHashOutcome::Sha256 {
                hex: expected_hex,
                method: RemoteHashMethod::CheckFileNameExtension,
            }
        );

        client.close().await.unwrap();
        let _ = srv_task.await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn copy_remote_reports_clear_error_when_neither_copy_data_nor_exec_available() {
        let (client_stream, mut server_stream) = tokio::io::duplex(16 * 1024);
        let srv = tokio::spawn(async move {
            let init = read_packet(&mut server_stream).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut server_stream, &ver.finish())
                .await
                .unwrap();
            while let Ok(pkt) = read_packet(&mut server_stream).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(req_id) = r.read_u32() else { break };
                let reply = if pkt.packet_type == SSH_FXP_LSTAT {
                    let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                    w.write_u32(req_id);
                    w.write_attrs(&FileAttributes {
                        size: Some(12),
                        permissions: Some(0o100644),
                        ..Default::default()
                    });
                    w.finish()
                } else {
                    let mut w = PacketWriter::new(SSH_FXP_STATUS);
                    w.write_u32(req_id);
                    w.write_u32(SSH_FX_OP_UNSUPPORTED);
                    w.write_str("unsupported");
                    w.write_str("");
                    w.finish()
                };
                if write_packet(&mut server_stream, &reply).await.is_err() {
                    break;
                }
            }
        });

        let client = SftpClient::from_stream(client_stream).await.unwrap();
        assert!(!client.supports_copy_data());
        let cancel = TransferCancelToken::new();
        let err = client
            .copy_remote("/a.txt", "/b.txt", &cancel)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("copy-data"));
        assert!(err.to_string().contains("SSH exec is unavailable"));

        let hash_res = client.hash_remote_file_sha256("/a.txt").await.unwrap();
        assert!(matches!(hash_res, RemoteHashOutcome::Unavailable(_)));

        client.close().await.unwrap();
        let _ = srv.await;
    }

    #[tokio::test]
    async fn resumable_upload_and_download_fall_back_cleanly_when_server_rejects_offset_seek() {
        use crate::sftp::protocol::{SSH_FXP_DATA, SSH_FXP_READ, SSH_FXP_WRITE};

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "pawsh-sftp-offset-fb-{}-{nanos}",
            std::process::id()
        ));
        let remote_root = root.join("remote");
        let local_root = root.join("local");
        std::fs::create_dir_all(&remote_root).unwrap();
        std::fs::create_dir_all(&local_root).unwrap();

        let payload: Vec<u8> = (0usize..70_000)
            .map(|i| u8::try_from((i * 13 + 7) % 251).unwrap())
            .collect();
        let local_src = local_root.join("upload.bin");
        std::fs::write(&local_src, &payload).unwrap();
        // Pre-seed partial remote file (first 16 KiB) to trigger auto-resume probe.
        std::fs::write(remote_root.join("upload.bin"), &payload[..16_384]).unwrap();

        // Pre-seed full remote file and partial local file for download fallback.
        std::fs::write(remote_root.join("download.bin"), &payload).unwrap();
        let local_dst = local_root.join("download.bin");
        std::fs::write(&local_dst, &payload[..16_384]).unwrap();

        let (client_stream, mut server_stream) = tokio::io::duplex(256 * 1024);
        let srv_root = remote_root.clone();
        let rejected_non_zero_write = Arc::new(AtomicUsize::new(0));
        let rejected_non_zero_read = Arc::new(AtomicUsize::new(0));
        let rw_srv = Arc::clone(&rejected_non_zero_write);
        let rr_srv = Arc::clone(&rejected_non_zero_read);

        let srv_task = tokio::spawn(async move {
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
            write_packet(&mut server_stream, &ver.finish())
                .await
                .unwrap();

            let resolve = |p: &str| srv_root.join(p.trim_start_matches('/'));
            let mut handles: HashMap<Vec<u8>, (PathBuf, u64)> = HashMap::new();
            let mut next_h = 1u32;

            while let Ok(pkt) = read_packet(&mut server_stream).await {
                let mut r = PacketReader::new(&pkt.payload);
                let Ok(req_id) = r.read_u32() else { break };
                let reply = match pkt.packet_type {
                    SSH_FXP_STAT | SSH_FXP_LSTAT => {
                        let p = r.read_str().unwrap_or_default();
                        match std::fs::metadata(resolve(&p)) {
                            Ok(meta) => {
                                let mut w = PacketWriter::new(SSH_FXP_ATTRS);
                                w.write_u32(req_id);
                                w.write_attrs(&FileAttributes {
                                    size: Some(meta.len()),
                                    permissions: Some(0o100644),
                                    ..Default::default()
                                });
                                w.finish()
                            }
                            Err(_) => status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "not found"),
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
                        if ok {
                            let h = next_h.to_be_bytes().to_vec();
                            next_h += 1;
                            handles.insert(h.clone(), (path, 0));
                            let mut w = PacketWriter::new(SSH_FXP_HANDLE);
                            w.write_u32(req_id);
                            w.write_bytes(&h);
                            w.finish()
                        } else {
                            status_pkt(req_id, SSH_FX_NO_SUCH_FILE, "not found")
                        }
                    }
                    SSH_FXP_WRITE => {
                        let h = r.read_bytes().unwrap_or_default();
                        let offset = r.read_u64().unwrap_or(0);
                        let data = r.read_bytes().unwrap_or_default();
                        if let Some((path, cursor)) = handles.get_mut(&h) {
                            // Simulate a server that rejects initial non-zero offset writes.
                            if *cursor == 0 && offset > 0 {
                                rw_srv.fetch_add(1, Ordering::Relaxed);
                                status_pkt(req_id, SSH_FX_OP_UNSUPPORTED, "offset seek unsupported")
                            } else {
                                use std::io::{Seek, SeekFrom, Write};
                                match std::fs::OpenOptions::new()
                                    .write(true)
                                    .open(&*path)
                                    .and_then(|mut f| {
                                        f.seek(SeekFrom::Start(offset))?;
                                        f.write_all(&data)
                                    }) {
                                    Ok(()) => {
                                        *cursor = offset + data.len() as u64;
                                        status_pkt(req_id, SSH_FX_OK, "ok")
                                    }
                                    Err(e) => status_pkt(req_id, 4, &e.to_string()),
                                }
                            }
                        } else {
                            status_pkt(req_id, 4, "bad handle")
                        }
                    }
                    SSH_FXP_READ => {
                        let h = r.read_bytes().unwrap_or_default();
                        let offset = r.read_u64().unwrap_or(0);
                        let req_len = r.read_u32().unwrap_or(0) as usize;
                        if let Some((path, cursor)) = handles.get_mut(&h) {
                            if *cursor == 0 && offset > 0 {
                                rr_srv.fetch_add(1, Ordering::Relaxed);
                                status_pkt(req_id, SSH_FX_OP_UNSUPPORTED, "offset read unsupported")
                            } else {
                                use std::io::{Read, Seek, SeekFrom};
                                match std::fs::File::open(&*path).and_then(|mut f| {
                                    f.seek(SeekFrom::Start(offset))?;
                                    let mut buf = vec![0u8; req_len];
                                    let n = f.read(&mut buf)?;
                                    buf.truncate(n);
                                    Ok(buf)
                                }) {
                                    Ok(buf) if buf.is_empty() => {
                                        status_pkt(req_id, SSH_FX_EOF, "eof")
                                    }
                                    Ok(buf) => {
                                        *cursor = offset + buf.len() as u64;
                                        let mut w = PacketWriter::with_capacity(
                                            SSH_FXP_DATA,
                                            buf.len() + 8,
                                        );
                                        w.write_u32(req_id);
                                        w.write_bytes(&buf);
                                        w.finish()
                                    }
                                    Err(e) => status_pkt(req_id, 4, &e.to_string()),
                                }
                            }
                        } else {
                            status_pkt(req_id, 4, "bad handle")
                        }
                    }
                    SSH_FXP_CLOSE => {
                        let h = r.read_bytes().unwrap_or_default();
                        handles.remove(&h);
                        status_pkt(req_id, SSH_FX_OK, "ok")
                    }
                    _ => status_pkt(req_id, SSH_FX_OP_UNSUPPORTED, "unsupported"),
                };
                if write_packet(&mut server_stream, &reply).await.is_err() {
                    break;
                }
            }
        });

        let client = SftpClient::from_stream(client_stream).await.unwrap();
        let cancel = TransferCancelToken::new();

        // Upload attempts resume at 16384, server rejects, client cleanly falls back to offset 0.
        let up = client
            .upload_file_resumable(&local_src, "/upload.bin", None, &cancel, |_| {})
            .await
            .unwrap();
        assert_eq!(rejected_non_zero_write.load(Ordering::Relaxed), 1);
        assert_eq!(up.resumed_from_offset, 0);
        assert_eq!(up.bytes_transferred, payload.len() as u64);
        assert_eq!(
            std::fs::read(remote_root.join("upload.bin")).unwrap(),
            payload
        );

        // Download attempts resume at 16384, server rejects, client cleanly falls back to offset 0.
        let dl = client
            .download_file_resumable("/download.bin", &local_dst, None, &cancel, |_| {})
            .await
            .unwrap();
        assert_eq!(rejected_non_zero_read.load(Ordering::Relaxed), 1);
        assert_eq!(dl.resumed_from_offset, 0);
        assert_eq!(dl.bytes_transferred, payload.len() as u64);
        assert_eq!(std::fs::read(&local_dst).unwrap(), payload);

        client.close().await.unwrap();
        let _ = srv_task.await;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remote_copy_and_sha256_exec_reject_missing_exit_status() {
        use crate::session::ExecOutput;

        let ok_copy = ExecOutput {
            stdout: Vec::new(),
            stderr: Vec::new(),
            exit_status: Some(0),
        };
        check_remote_copy_exec_output(&ok_copy).unwrap();

        let failed_copy = ExecOutput {
            stdout: Vec::new(),
            stderr: b"cp: permission denied\n".to_vec(),
            exit_status: Some(1),
        };
        assert!(
            check_remote_copy_exec_output(&failed_copy)
                .unwrap_err()
                .to_string()
                .contains("cp: permission denied")
        );

        let killed_copy = ExecOutput {
            stdout: Vec::new(),
            stderr: Vec::new(),
            exit_status: None,
        };
        assert!(
            check_remote_copy_exec_output(&killed_copy)
                .unwrap_err()
                .to_string()
                .contains("without an exit status")
        );

        let valid_hex = "a".repeat(64);
        let ok_hash = ExecOutput {
            stdout: format!("{valid_hex}  /tmp/f.bin\n").into_bytes(),
            stderr: Vec::new(),
            exit_status: Some(0),
        };
        assert_eq!(
            evaluate_remote_sha256_exec_output(&ok_hash),
            RemoteHashOutcome::Sha256 {
                hex: valid_hex.clone(),
                method: RemoteHashMethod::SshExecFallback,
            }
        );

        // Even if stdout contains hex output, exit_status == None must report Unavailable.
        let interrupted_hash = ExecOutput {
            stdout: format!("{valid_hex}  /tmp/f.bin\n").into_bytes(),
            stderr: Vec::new(),
            exit_status: None,
        };
        match evaluate_remote_sha256_exec_output(&interrupted_hash) {
            RemoteHashOutcome::Unavailable(reason) => {
                assert!(reason.contains("without an exit status"));
            }
            RemoteHashOutcome::Sha256 { .. } => {
                panic!("exit_status == None must never be accepted as a valid SHA-256 digest");
            }
        }
    }
}
