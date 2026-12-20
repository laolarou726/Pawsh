//! Pure-Rust SCP file transfer client over multiplexed `russh` `exec` channels.
//!
//! Supports single files and recursive directory trees (`scp -t` / `scp -r -t` / `scp -f` /
//! `scp -r -f`), strict POSIX shell quoting, CVE-2019-6111 path-traversal protection,
//! cooperative cancellation, live progress callbacks, remote CWD detection, and automatic
//! SFTP fallback when the remote host does not ship an `scp` binary.

use crate::session::LiveSshSession;
use crate::sftp::{SftpClient, SftpError, TransferCancelToken, TransferProgress, join_remote_path};
use pawsh_core::TransportError;
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

/// Chunk size for SCP data streaming (32 KiB).
const SCP_CHUNK_SIZE: usize = 32 * 1024;

/// Maximum length of a single SCP protocol control line (`C...`, `D...`, error text).
const MAX_SCP_LINE_BYTES: usize = 8 * 1024;

/// Error returned by SCP transfer operations.
#[derive(Debug, Error)]
pub enum ScpError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("remote host does not provide `scp`: {0}")]
    RemoteScpUnavailable(String),
    #[error("remote SCP error: {0}")]
    RemoteError(String),
    #[error("SCP protocol violation: {0}")]
    Protocol(String),
    #[error("unsafe SCP entry name rejected: {0}")]
    UnsafePath(String),
    #[error("SFTP fallback failed: {0}")]
    SftpFallback(#[from] SftpError),
    #[error("transfer cancelled")]
    Cancelled,
}

/// Strictly quotes an arbitrary string as a single POSIX shell argument using single quotes.
///
/// Rejects strings containing NUL (`\0`) bytes.
pub fn shell_quote_posix(arg: &str) -> Result<String, ScpError> {
    if arg.as_bytes().contains(&0) {
        return Err(ScpError::UnsafePath("path contains NUL byte".to_string()));
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('\'');
    for ch in arg.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    Ok(out)
}

/// Validates a filename received from or sent over the SCP wire protocol to prevent
/// directory-traversal and header-injection attacks (CVE-2019-6111).
pub fn validate_scp_entry_name(name: &str) -> Result<(), ScpError> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(ScpError::UnsafePath(format!("invalid entry name '{name}'")));
    }
    if name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.contains('\n')
        || name.contains('\r')
    {
        return Err(ScpError::UnsafePath(format!(
            "entry name contains forbidden path/control character: '{name}'"
        )));
    }
    Ok(())
}

/// Summary returned after an SCP upload or download completes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScpTransferSummary {
    pub bytes_transferred: u64,
    pub files_transferred: usize,
    pub used_sftp_fallback: bool,
}

/// SCP file transfer client bound to a shareable [`LiveSshSession`].
#[derive(Clone)]
pub struct ScpClient {
    session: LiveSshSession,
}

impl ScpClient {
    pub fn from_live_session(session: LiveSshSession) -> Self {
        Self { session }
    }

    pub fn session(&self) -> &LiveSshSession {
        &self.session
    }

    /// Resolves the target remote directory for drag-and-drop uploads:
    /// prefers an OSC 7 CWD reported by the terminal when available, otherwise probes `pwd`
    /// over a one-shot exec channel, falling back to `"."`.
    pub async fn resolve_target_directory(&self, osc7_cwd: Option<&str>) -> String {
        if let Some(cwd) = osc7_cwd.map(str::trim).filter(|s| !s.is_empty()) {
            return cwd.to_string();
        }
        match self
            .session
            .exec_oneshot("pwd", Duration::from_secs(5))
            .await
        {
            Ok(out) if out.exit_status.unwrap_or(0) == 0 => {
                let text = out.stdout_lossy().trim().to_string();
                if !text.is_empty() {
                    return text;
                }
            }
            _ => {}
        }
        ".".to_string()
    }

    /// Uploads a single local file into `remote_target_dir` via `scp -t`.
    pub async fn upload_file<F>(
        &self,
        local_path: &Path,
        remote_target_dir: &str,
        cancel: &TransferCancelToken,
        on_progress: F,
    ) -> Result<ScpTransferSummary, ScpError>
    where
        F: FnMut(TransferProgress),
    {
        self.upload_paths(
            &[local_path.to_path_buf()],
            remote_target_dir,
            cancel,
            on_progress,
        )
        .await
    }

    /// Uploads one or more local files and/or directories recursively into `remote_target_dir`.
    pub async fn upload_paths<F>(
        &self,
        local_paths: &[PathBuf],
        remote_target_dir: &str,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<ScpTransferSummary, ScpError>
    where
        F: FnMut(TransferProgress),
    {
        if cancel.is_cancelled() {
            return Err(ScpError::Cancelled);
        }
        if local_paths.is_empty() {
            return Ok(ScpTransferSummary {
                bytes_transferred: 0,
                files_transferred: 0,
                used_sftp_fallback: false,
            });
        }

        let plan = build_upload_plan(local_paths)?;
        let quoted_dir = shell_quote_posix(remote_target_dir)?;
        let cmd = if plan.has_dirs || local_paths.len() > 1 {
            format!("scp -r -t -- {quoted_dir}")
        } else {
            format!("scp -t -- {quoted_dir}")
        };

        let channel = self.session.open_session_channel().await?;
        channel.exec(true, cmd.into_bytes()).await.map_err(|err| {
            ScpError::Transport(TransportError::ConnectionFailed(format!(
                "failed to exec remote scp sink: {err}"
            )))
        })?;

        let stream = channel.into_stream();
        upload_plan_over_stream(stream, &plan, cancel, &mut on_progress).await
    }

    /// Uploads `local_paths` via SCP, transparently falling back to [`SftpClient`] if the remote
    /// host does not have an `scp` binary installed (e.g. minimal containers or modern OpenSSH).
    pub async fn upload_paths_with_fallback<F>(
        &self,
        local_paths: &[PathBuf],
        remote_target_dir: &str,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<ScpTransferSummary, ScpError>
    where
        F: FnMut(TransferProgress),
    {
        match self
            .upload_paths(local_paths, remote_target_dir, cancel, &mut on_progress)
            .await
        {
            Ok(summary) => Ok(summary),
            Err(ScpError::RemoteScpUnavailable(_)) => {
                let sftp = SftpClient::from_live_session(self.session.clone()).await?;
                let plan = build_upload_plan(local_paths)?;
                let mut total_sent = 0u64;
                let mut files_done = 0usize;

                // Track remote directory stack corresponding to plan ops.
                let mut remote_stack = vec![remote_target_dir.to_string()];
                for op in &plan.ops {
                    if cancel.is_cancelled() {
                        let _ = sftp.close().await;
                        return Err(ScpError::Cancelled);
                    }
                    match op {
                        UploadOp::EnterDir { name, mode } => {
                            let parent = remote_stack.last().unwrap();
                            let next = join_remote_path(parent, name);
                            match sftp.mkdir(&next, Some(*mode)).await {
                                Ok(()) => {}
                                Err(SftpError::Cancelled) => {
                                    let _ = sftp.close().await;
                                    return Err(ScpError::Cancelled);
                                }
                                Err(err) => {
                                    // Ignore error if directory already exists.
                                    if !sftp.stat(&next).await.is_ok_and(|m| m.is_dir()) {
                                        let _ = sftp.close().await;
                                        return Err(ScpError::SftpFallback(err));
                                    }
                                }
                            }
                            remote_stack.push(next);
                        }
                        UploadOp::LeaveDir => {
                            if remote_stack.len() > 1 {
                                remote_stack.pop();
                            }
                        }
                        UploadOp::File {
                            local_path, name, ..
                        } => {
                            let parent = remote_stack.last().unwrap();
                            let remote_file = join_remote_path(parent, name);
                            let base_sent = total_sent;
                            let items_total = plan.total_files;
                            let total_bytes = plan.total_bytes;
                            let item_name = name.clone();

                            let written = match sftp
                                .upload_file(local_path, &remote_file, cancel, |p| {
                                    on_progress(TransferProgress {
                                        bytes_transferred: base_sent + p.bytes_transferred,
                                        total_bytes,
                                        current_item: item_name.clone(),
                                        items_completed: files_done,
                                        items_total,
                                    });
                                })
                                .await
                            {
                                Ok(n) => n,
                                Err(err) => {
                                    let _ = sftp.close().await;
                                    return Err(map_sftp_fallback_error(err));
                                }
                            };
                            total_sent += written;
                            files_done += 1;
                            on_progress(TransferProgress {
                                bytes_transferred: total_sent,
                                total_bytes: total_bytes.max(total_sent),
                                current_item: name.clone(),
                                items_completed: files_done,
                                items_total,
                            });
                        }
                    }
                }

                let _ = sftp.close().await;
                Ok(ScpTransferSummary {
                    bytes_transferred: total_sent,
                    files_transferred: files_done,
                    used_sftp_fallback: true,
                })
            }
            Err(other) => Err(other),
        }
    }

    /// Downloads a single remote file via `scp -f` to `local_dest` (either a target file path
    /// or an existing local directory).
    pub async fn download_file<F>(
        &self,
        remote_path: &str,
        local_dest: &Path,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<ScpTransferSummary, ScpError>
    where
        F: FnMut(TransferProgress),
    {
        if cancel.is_cancelled() {
            return Err(ScpError::Cancelled);
        }
        let quoted = shell_quote_posix(remote_path)?;
        let cmd = format!("scp -f -- {quoted}");
        let channel = self.session.open_session_channel().await?;
        channel.exec(true, cmd.into_bytes()).await.map_err(|err| {
            ScpError::Transport(TransportError::ConnectionFailed(format!(
                "failed to exec remote scp source: {err}"
            )))
        })?;
        download_over_stream(
            channel.into_stream(),
            local_dest,
            false,
            cancel,
            &mut on_progress,
        )
        .await
    }

    /// Recursively downloads a remote directory via `scp -r -f` into `local_dest_dir`.
    pub async fn download_dir<F>(
        &self,
        remote_path: &str,
        local_dest_dir: &Path,
        cancel: &TransferCancelToken,
        mut on_progress: F,
    ) -> Result<ScpTransferSummary, ScpError>
    where
        F: FnMut(TransferProgress),
    {
        if cancel.is_cancelled() {
            return Err(ScpError::Cancelled);
        }
        let quoted = shell_quote_posix(remote_path)?;
        let cmd = format!("scp -r -f -- {quoted}");
        let channel = self.session.open_session_channel().await?;
        channel.exec(true, cmd.into_bytes()).await.map_err(|err| {
            ScpError::Transport(TransportError::ConnectionFailed(format!(
                "failed to exec remote recursive scp source: {err}"
            )))
        })?;
        download_over_stream(
            channel.into_stream(),
            local_dest_dir,
            true,
            cancel,
            &mut on_progress,
        )
        .await
    }
}

#[derive(Debug)]
enum UploadOp {
    EnterDir {
        name: String,
        mode: u32,
    },
    LeaveDir,
    File {
        local_path: PathBuf,
        name: String,
        size: u64,
        mode: u32,
    },
}

#[derive(Debug)]
struct UploadPlan {
    ops: Vec<UploadOp>,
    total_bytes: u64,
    total_files: usize,
    has_dirs: bool,
}

/// Maximum nested directory depth walked when building an SCP upload plan.
const MAX_SCP_DIR_DEPTH: usize = 64;

fn map_sftp_fallback_error(err: SftpError) -> ScpError {
    match err {
        SftpError::Cancelled => ScpError::Cancelled,
        other => ScpError::SftpFallback(other),
    }
}

fn build_upload_plan(paths: &[PathBuf]) -> Result<UploadPlan, ScpError> {
    let mut ops = Vec::new();
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    let mut has_dirs = false;
    let mut visited_dirs = std::collections::HashSet::new();

    for root in paths {
        collect_path_ops(
            root,
            0,
            &mut visited_dirs,
            &mut ops,
            &mut total_bytes,
            &mut total_files,
            &mut has_dirs,
        )?;
    }

    Ok(UploadPlan {
        ops,
        total_bytes,
        total_files,
        has_dirs,
    })
}

fn collect_path_ops(
    path: &Path,
    depth: usize,
    visited_dirs: &mut std::collections::HashSet<PathBuf>,
    ops: &mut Vec<UploadOp>,
    total_bytes: &mut u64,
    total_files: &mut usize,
    has_dirs: &mut bool,
) -> Result<(), ScpError> {
    if depth > MAX_SCP_DIR_DEPTH {
        tracing::warn!(
            path = %path.display(),
            depth,
            "skipping deeply nested directory during SCP upload plan"
        );
        return Ok(());
    }

    let sym_meta = std::fs::symlink_metadata(path)?;
    // Never follow nested symlinks (prevents symlink-loop stack overflow and unintended exfil).
    // If the user explicitly dropped a top-level symlink (depth == 0), resolve it once.
    let meta = if sym_meta.file_type().is_symlink() {
        if depth > 0 {
            return Ok(());
        }
        std::fs::metadata(path)?
    } else {
        sym_meta
    };

    let name = path
        .file_name()
        .ok_or_else(|| ScpError::UnsafePath(format!("path has no filename: {}", path.display())))?
        .to_string_lossy()
        .into_owned();
    validate_scp_entry_name(&name)?;

    if meta.is_dir() {
        if let Ok(canon) = std::fs::canonicalize(path)
            && !visited_dirs.insert(canon)
        {
            return Ok(());
        }
        *has_dirs = true;
        let mode = file_mode(&meta, 0o755);
        ops.push(UploadOp::EnterDir { name, mode });

        let mut children: Vec<PathBuf> = std::fs::read_dir(path)?
            .filter_map(|e| e.ok().map(|de| de.path()))
            .collect();
        children.sort();
        for child in children {
            collect_path_ops(
                &child,
                depth + 1,
                visited_dirs,
                ops,
                total_bytes,
                total_files,
                has_dirs,
            )?;
        }
        ops.push(UploadOp::LeaveDir);
    } else if meta.is_file() {
        let size = meta.len();
        let mode = file_mode(&meta, 0o644);
        *total_bytes = total_bytes.saturating_add(size);
        *total_files += 1;
        ops.push(UploadOp::File {
            local_path: path.to_path_buf(),
            name,
            size,
            mode,
        });
    }
    Ok(())
}

#[cfg(unix)]
fn file_mode(meta: &std::fs::Metadata, _fallback: u32) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
fn file_mode(_meta: &std::fs::Metadata, fallback: u32) -> u32 {
    fallback
}

/// Executes an [`UploadPlan`] against any SCP sink stream (`scp [-r] -t`).
async fn upload_plan_over_stream<S, F>(
    stream: S,
    plan: &UploadPlan,
    cancel: &TransferCancelToken,
    on_progress: &mut F,
) -> Result<ScpTransferSummary, ScpError>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnMut(TransferProgress),
{
    let (read_half, mut writer) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);

    // Wait for initial 0x00 ready byte from remote `scp -t`.
    read_scp_ack(&mut reader, true).await?;

    let mut bytes_sent = 0u64;
    let mut files_done = 0usize;
    let mut buf = vec![0u8; SCP_CHUNK_SIZE];

    for op in &plan.ops {
        if cancel.is_cancelled() {
            return Err(ScpError::Cancelled);
        }
        match op {
            UploadOp::EnterDir { name, mode } => {
                let header = format!("D{:04o} 0 {name}\n", mode & 0o7777);
                writer.write_all(header.as_bytes()).await?;
                writer.flush().await?;
                read_scp_ack(&mut reader, false).await?;
            }
            UploadOp::LeaveDir => {
                writer.write_all(b"E\n").await?;
                writer.flush().await?;
                read_scp_ack(&mut reader, false).await?;
            }
            UploadOp::File {
                local_path,
                name,
                size,
                mode,
            } => {
                let header = format!("C{:04o} {size} {name}\n", mode & 0o7777);
                writer.write_all(header.as_bytes()).await?;
                writer.flush().await?;
                read_scp_ack(&mut reader, false).await?;

                let mut file = tokio::fs::File::open(local_path).await?;
                let mut remaining = *size;
                while remaining > 0 {
                    if cancel.is_cancelled() {
                        return Err(ScpError::Cancelled);
                    }
                    let want = (remaining as usize).min(buf.len());
                    let n = file.read(&mut buf[..want]).await?;
                    if n == 0 {
                        return Err(ScpError::Io(std::io::Error::new(
                            std::io::ErrorKind::UnexpectedEof,
                            format!(
                                "local file '{}' shrank during SCP upload",
                                local_path.display()
                            ),
                        )));
                    }
                    writer.write_all(&buf[..n]).await?;
                    remaining -= n as u64;
                    bytes_sent += n as u64;
                    on_progress(TransferProgress {
                        bytes_transferred: bytes_sent,
                        total_bytes: plan.total_bytes,
                        current_item: name.clone(),
                        items_completed: files_done,
                        items_total: plan.total_files,
                    });
                }

                // Trailing 0x00 terminator byte for this file.
                writer.write_all(&[0u8]).await?;
                writer.flush().await?;
                read_scp_ack(&mut reader, false).await?;

                files_done += 1;
                on_progress(TransferProgress {
                    bytes_transferred: bytes_sent,
                    total_bytes: plan.total_bytes.max(bytes_sent),
                    current_item: name.clone(),
                    items_completed: files_done,
                    items_total: plan.total_files,
                });
            }
        }
    }

    let _ = writer.shutdown().await;

    Ok(ScpTransferSummary {
        bytes_transferred: bytes_sent,
        files_transferred: files_done,
        used_sftp_fallback: false,
    })
}

/// Executes an SCP source download (`scp [-r] -f`) over any `AsyncRead + AsyncWrite` stream.
async fn download_over_stream<S, F>(
    stream: S,
    local_dest: &Path,
    recursive: bool,
    cancel: &TransferCancelToken,
    on_progress: &mut F,
) -> Result<ScpTransferSummary, ScpError>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnMut(TransferProgress),
{
    let (read_half, mut writer) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);

    // Signal readiness to remote `scp -f`.
    writer.write_all(&[0u8]).await?;
    writer.flush().await?;

    let mut dir_stack: Vec<PathBuf> = if recursive || local_dest.is_dir() {
        tokio::fs::create_dir_all(local_dest).await?;
        vec![local_dest.to_path_buf()]
    } else {
        Vec::new()
    };

    let mut bytes_received = 0u64;
    let mut files_received = 0usize;
    let mut buf = vec![0u8; SCP_CHUNK_SIZE];

    loop {
        if cancel.is_cancelled() {
            return Err(ScpError::Cancelled);
        }

        let mut opcode = [0u8; 1];
        match reader.read_exact(&mut opcode).await {
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => {
                if files_received == 0 && dir_stack.len() <= usize::from(recursive) {
                    // Remote closed before sending any file/dir — could be missing `scp` or empty.
                    break;
                }
                break;
            }
            Err(err) => return Err(ScpError::Io(err)),
        }

        match opcode[0] {
            0x01 | 0x02 => {
                let msg = read_bounded_line(&mut reader).await?;
                if looks_like_scp_missing(&msg) {
                    return Err(ScpError::RemoteScpUnavailable(msg));
                }
                return Err(ScpError::RemoteError(msg));
            }
            b'T' => {
                // Timestamp record `T<mtime> 0 <atime> 0\n` — acknowledge and continue.
                let _line = read_bounded_line(&mut reader).await?;
                writer.write_all(&[0u8]).await?;
                writer.flush().await?;
            }
            b'D' => {
                let line = read_bounded_line(&mut reader).await?;
                let (_mode, _size, name) = parse_scp_cd_line(&line)?;
                validate_scp_entry_name(&name)?;
                let parent = dir_stack.last().map_or(local_dest, PathBuf::as_path);
                let next_dir = parent.join(&name);
                tokio::fs::create_dir_all(&next_dir).await?;
                dir_stack.push(next_dir);
                writer.write_all(&[0u8]).await?;
                writer.flush().await?;
            }
            b'E' => {
                let _line = read_bounded_line(&mut reader).await?;
                writer.write_all(&[0u8]).await?;
                writer.flush().await?;
                if dir_stack.len() > 1 {
                    dir_stack.pop();
                } else {
                    break;
                }
            }
            b'C' => {
                let line = read_bounded_line(&mut reader).await?;
                let (_mode, file_size, name) = parse_scp_cd_line(&line)?;
                validate_scp_entry_name(&name)?;

                let dest_file = if let Some(dir) = dir_stack.last() {
                    dir.join(&name)
                } else {
                    if let Some(parent) = local_dest.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        tokio::fs::create_dir_all(parent).await?;
                    }
                    local_dest.to_path_buf()
                };

                // Acknowledge header so remote starts sending raw bytes.
                writer.write_all(&[0u8]).await?;
                writer.flush().await?;

                let mut file = tokio::fs::File::create(&dest_file).await?;
                let mut remaining = file_size;
                let mut file_received = 0u64;
                while remaining > 0 {
                    if cancel.is_cancelled() {
                        drop(file);
                        let _ = tokio::fs::remove_file(&dest_file).await;
                        return Err(ScpError::Cancelled);
                    }
                    let want = (remaining as usize).min(buf.len());
                    let n = reader.read(&mut buf[..want]).await?;
                    if n == 0 {
                        return Err(ScpError::Protocol(
                            "unexpected EOF while reading SCP file payload".to_string(),
                        ));
                    }
                    file.write_all(&buf[..n]).await?;
                    remaining -= n as u64;
                    file_received += n as u64;
                    bytes_received += n as u64;
                    on_progress(TransferProgress {
                        bytes_transferred: file_received,
                        total_bytes: file_size,
                        current_item: name.clone(),
                        items_completed: files_received,
                        items_total: files_received + 1,
                    });
                }
                file.flush().await?;

                // Read trailing status byte from remote after file payload.
                read_scp_ack(&mut reader, false).await?;

                // Send OK acknowledgement back to remote.
                writer.write_all(&[0u8]).await?;
                writer.flush().await?;

                files_received += 1;
                on_progress(TransferProgress {
                    bytes_transferred: file_size,
                    total_bytes: file_size,
                    current_item: name,
                    items_completed: files_received,
                    items_total: files_received,
                });

                if !recursive && dir_stack.is_empty() {
                    break;
                }
            }
            other => {
                // If the remote shell printed a plain text error ("sh: scp: not found\n"),
                // capture the rest of the line so fallback can trigger cleanly.
                let rest = read_bounded_line(&mut reader).await.unwrap_or_default();
                let full = format!("{}{}", other as char, rest);
                if looks_like_scp_missing(&full) {
                    return Err(ScpError::RemoteScpUnavailable(full));
                }
                return Err(ScpError::Protocol(format!(
                    "unexpected SCP opcode 0x{other:02x}: {full}"
                )));
            }
        }
    }

    Ok(ScpTransferSummary {
        bytes_transferred: bytes_received,
        files_transferred: files_received,
        used_sftp_fallback: false,
    })
}

async fn read_scp_ack<R: AsyncBufReadExt + Unpin>(
    reader: &mut R,
    initial_handshake: bool,
) -> Result<(), ScpError> {
    let mut byte = [0u8; 1];
    match reader.read_exact(&mut byte).await {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof && initial_handshake => {
            return Err(ScpError::RemoteScpUnavailable(
                "remote scp closed before initial ready byte (scp may not be installed)"
                    .to_string(),
            ));
        }
        Err(err) => return Err(ScpError::Io(err)),
    }

    match byte[0] {
        0x00 => Ok(()),
        0x01 | 0x02 => {
            let msg = read_bounded_line(reader).await?;
            if looks_like_scp_missing(&msg) {
                Err(ScpError::RemoteScpUnavailable(msg))
            } else {
                Err(ScpError::RemoteError(msg))
            }
        }
        other => {
            let rest = read_bounded_line(reader).await.unwrap_or_default();
            let full = format!("{}{}", other as char, rest);
            if initial_handshake || looks_like_scp_missing(&full) {
                Err(ScpError::RemoteScpUnavailable(full))
            } else {
                Err(ScpError::Protocol(format!(
                    "invalid SCP acknowledgement byte 0x{other:02x}: {full}"
                )))
            }
        }
    }
}

async fn read_bounded_line<R: AsyncBufReadExt + Unpin>(reader: &mut R) -> Result<String, ScpError> {
    let mut raw = Vec::new();
    let mut byte = [0u8; 1];
    while raw.len() < MAX_SCP_LINE_BYTES {
        let n = reader.read(&mut byte).await?;
        if n == 0 || byte[0] == b'\n' {
            break;
        }
        raw.push(byte[0]);
    }
    if raw.last() == Some(&b'\r') {
        raw.pop();
    }
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

fn parse_scp_cd_line(line: &str) -> Result<(u32, u64, String), ScpError> {
    let mut parts = line.splitn(3, ' ');
    let mode_str = parts
        .next()
        .ok_or_else(|| ScpError::Protocol(format!("missing SCP mode in '{line}'")))?;
    let size_str = parts
        .next()
        .ok_or_else(|| ScpError::Protocol(format!("missing SCP size in '{line}'")))?;
    let name = parts
        .next()
        .ok_or_else(|| ScpError::Protocol(format!("missing SCP filename in '{line}'")))?;

    let mode = u32::from_str_radix(mode_str, 8)
        .map_err(|_| ScpError::Protocol(format!("invalid octal SCP mode '{mode_str}'")))?;
    let size = size_str
        .parse::<u64>()
        .map_err(|_| ScpError::Protocol(format!("invalid SCP size '{size_str}'")))?;
    Ok((mode, size, name.to_string()))
}

fn looks_like_scp_missing(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("not found")
        || lower.contains("no such file or directory")
        || lower.contains("command not found")
        || lower.contains("exit status 127")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d =
            std::env::temp_dir().join(format!("pawsh-scp-{label}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn posix_shell_quoting_handles_spaces_quotes_and_rejects_nul() {
        assert_eq!(shell_quote_posix("/tmp/a b").unwrap(), "'/tmp/a b'");
        assert_eq!(
            shell_quote_posix("it's $(rm -rf /)").unwrap(),
            "'it'\\''s $(rm -rf /)'"
        );
        assert!(shell_quote_posix("bad\0path").is_err());
    }

    #[test]
    fn validate_scp_entry_name_blocks_traversal_and_control_chars() {
        assert!(validate_scp_entry_name("report.pdf").is_ok());
        assert!(validate_scp_entry_name(".env").is_ok());
        assert!(validate_scp_entry_name("").is_err());
        assert!(validate_scp_entry_name(".").is_err());
        assert!(validate_scp_entry_name("..").is_err());
        assert!(validate_scp_entry_name("../etc/passwd").is_err());
        assert!(validate_scp_entry_name("a/b").is_err());
        assert!(validate_scp_entry_name("a\\b").is_err());
        assert!(validate_scp_entry_name("foo\nbar").is_err());
    }

    #[tokio::test]
    async fn scp_upload_and_download_roundtrip_over_duplex_stream() {
        let dir = temp_dir("roundtrip");
        let src_dir = dir.join("src");
        let nested = src_dir.join("sub");
        std::fs::create_dir_all(&nested).unwrap();
        let file_a = src_dir.join("a.txt");
        let file_b = nested.join("b.bin");
        std::fs::write(&file_a, b"hello scp world").unwrap();
        std::fs::write(&file_b, vec![0xABu8; 40_000]).unwrap();

        let plan = build_upload_plan(std::slice::from_ref(&src_dir)).unwrap();
        assert!(plan.has_dirs);
        assert_eq!(plan.total_files, 2);

        let (client_end, mut server_end) = tokio::io::duplex(64 * 1024);

        // Minimal mock SCP sink server verifying D/C/E protocol framing & payload bytes.
        let sink_task = tokio::spawn(async move {
            let mut captured = Vec::new();
            server_end.write_all(&[0u8]).await.unwrap();
            let (r, mut w) = tokio::io::split(server_end);
            let mut reader = BufReader::new(r);
            let mut depth = 0usize;
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).await.unwrap();
                if n == 0 {
                    break;
                }
                let trimmed = line.trim_end_matches('\n');
                if trimmed.starts_with('D') {
                    depth += 1;
                    w.write_all(&[0u8]).await.unwrap();
                } else if trimmed == "E" {
                    depth = depth.saturating_sub(1);
                    w.write_all(&[0u8]).await.unwrap();
                    if depth == 0 {
                        break;
                    }
                } else if let Some(rest) = trimmed.strip_prefix('C') {
                    let (_m, sz, fname) = parse_scp_cd_line(rest).unwrap();
                    w.write_all(&[0u8]).await.unwrap();
                    let mut body = vec![0u8; sz as usize];
                    reader.read_exact(&mut body).await.unwrap();
                    let mut zero = [0u8; 1];
                    reader.read_exact(&mut zero).await.unwrap();
                    assert_eq!(zero[0], 0);
                    captured.push((fname, body));
                    w.write_all(&[0u8]).await.unwrap();
                }
            }
            captured
        });

        let cancel = TransferCancelToken::new();
        let mut progress_updates = 0usize;
        let summary = upload_plan_over_stream(client_end, &plan, &cancel, &mut |_p| {
            progress_updates += 1;
        })
        .await
        .unwrap();

        let captured = sink_task.await.unwrap();
        assert_eq!(summary.files_transferred, 2);
        assert_eq!(summary.bytes_transferred, 15 + 40_000);
        assert!(progress_updates >= 2);
        assert_eq!(captured.len(), 2);
        assert_eq!(captured[0].0, "a.txt");
        assert_eq!(captured[0].1, b"hello scp world");
        assert_eq!(captured[1].0, "b.bin");
        assert_eq!(captured[1].1.len(), 40_000);

        // Now test download_over_stream (and path traversal defense).
        let dl_dir = dir.join("dl");
        let (dl_client, mut dl_server) = tokio::io::duplex(64 * 1024);
        let src_task = tokio::spawn(async move {
            let mut ready = [0u8; 1];
            dl_server.read_exact(&mut ready).await.unwrap();
            assert_eq!(ready[0], 0);
            dl_server.write_all(b"D0755 0 pkg\n").await.unwrap();
            dl_server.read_exact(&mut ready).await.unwrap();
            dl_server.write_all(b"C0644 5 hi.txt\n").await.unwrap();
            dl_server.read_exact(&mut ready).await.unwrap();
            dl_server.write_all(b"hello\x00").await.unwrap();
            dl_server.read_exact(&mut ready).await.unwrap();
            dl_server.write_all(b"E\n").await.unwrap();
            dl_server.read_exact(&mut ready).await.unwrap();
        });

        let dl_summary = download_over_stream(dl_client, &dl_dir, true, &cancel, &mut |_| {})
            .await
            .unwrap();
        src_task.await.unwrap();
        assert_eq!(dl_summary.files_transferred, 1);
        assert_eq!(dl_summary.bytes_transferred, 5);
        assert_eq!(
            std::fs::read(dl_dir.join("pkg").join("hi.txt")).unwrap(),
            b"hello"
        );

        // Malicious `../escape` filename from rogue server MUST be rejected.
        let (bad_client, mut bad_server) = tokio::io::duplex(4096);
        let bad_task = tokio::spawn(async move {
            let mut ready = [0u8; 1];
            let _ = bad_server.read_exact(&mut ready).await;
            let _ = bad_server.write_all(b"C0644 4 ../pwned\n").await;
        });
        let err = download_over_stream(bad_client, &dl_dir, true, &cancel, &mut |_| {})
            .await
            .unwrap_err();
        assert!(matches!(err, ScpError::UnsafePath(_)));
        bad_task.await.unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sftp_fallback_error_mapping_preserves_cancellation_and_depth_guard_bounds_plan() {
        assert!(matches!(
            map_sftp_fallback_error(SftpError::Cancelled),
            ScpError::Cancelled
        ));
        assert!(matches!(
            map_sftp_fallback_error(SftpError::Closed),
            ScpError::SftpFallback(SftpError::Closed)
        ));

        // Verify depth limit prevents unbounded recursion.
        let dir = std::env::temp_dir().join(format!("pawsh_scp_depth_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("ok.txt");
        std::fs::write(&f, b"hi").unwrap();

        let mut ops = Vec::new();
        let mut bytes = 0u64;
        let mut files = 0usize;
        let mut has_dirs = false;
        let mut visited = std::collections::HashSet::new();
        collect_path_ops(
            &dir,
            MAX_SCP_DIR_DEPTH + 1,
            &mut visited,
            &mut ops,
            &mut bytes,
            &mut files,
            &mut has_dirs,
        )
        .unwrap();
        assert!(ops.is_empty());

        // Normal depth succeeds and collects file once; repeating same canonical dir is skipped.
        collect_path_ops(
            &dir,
            0,
            &mut visited,
            &mut ops,
            &mut bytes,
            &mut files,
            &mut has_dirs,
        )
        .unwrap();
        assert_eq!(files, 1);
        assert_eq!(bytes, 2);
        collect_path_ops(
            &dir,
            0,
            &mut visited,
            &mut ops,
            &mut bytes,
            &mut files,
            &mut has_dirs,
        )
        .unwrap();
        assert_eq!(
            files, 1,
            "already-visited canonical directory must be skipped"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
