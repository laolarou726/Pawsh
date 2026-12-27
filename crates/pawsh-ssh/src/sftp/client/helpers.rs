use crate::sftp::protocol::{
    FileAttributes, PacketReader, RawPacket, SSH_FX_OK, SSH_FXP_ATTRS, SSH_FXP_DATA,
    SSH_FXP_HANDLE, SSH_FXP_NAME, SSH_FXP_STATUS,
};
use crate::sftp::{SftpDirEntry, SftpError, SftpFileKind, TransferCancelToken};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{MAX_SFTP_UPLOAD_DEPTH, SFTP_PROGRESS_MIN_BYTES, SFTP_PROGRESS_MIN_INTERVAL};

pub(super) fn is_offset_seek_rejected(err: &SftpError) -> bool {
    matches!(
        err,
        SftpError::Status { code, .. }
            if *code == crate::sftp::protocol::SSH_FX_OP_UNSUPPORTED
                || *code == crate::sftp::protocol::SSH_FX_BAD_MESSAGE
                || *code == crate::sftp::protocol::SSH_FX_FAILURE
    )
}

pub(crate) fn parse_status_payload(
    payload: &[u8],
) -> Result<crate::sftp::protocol::StatusPayload, SftpError> {
    let mut r = PacketReader::new(payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_status()?)
}

pub(crate) fn expect_ok_status(resp: &RawPacket) -> Result<(), SftpError> {
    if resp.packet_type != SSH_FXP_STATUS {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_STATUS (101), got {}",
            resp.packet_type
        )));
    }
    let st = parse_status_payload(&resp.payload)?;
    if st.code == SSH_FX_OK {
        Ok(())
    } else {
        Err(SftpError::Status {
            code: st.code,
            message: st.message,
        })
    }
}

pub(super) fn parse_handle_response(resp: &RawPacket) -> Result<Vec<u8>, SftpError> {
    if resp.packet_type == SSH_FXP_STATUS {
        let st = parse_status_payload(&resp.payload)?;
        return Err(SftpError::Status {
            code: st.code,
            message: st.message,
        });
    }
    if resp.packet_type != SSH_FXP_HANDLE {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_HANDLE (102), got {}",
            resp.packet_type
        )));
    }
    let mut r = PacketReader::new(&resp.payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_bytes()?)
}

pub(super) fn parse_attrs_response(resp: &RawPacket) -> Result<FileAttributes, SftpError> {
    if resp.packet_type == SSH_FXP_STATUS {
        let st = parse_status_payload(&resp.payload)?;
        return Err(SftpError::Status {
            code: st.code,
            message: st.message,
        });
    }
    if resp.packet_type != SSH_FXP_ATTRS {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_ATTRS (105), got {}",
            resp.packet_type
        )));
    }
    let mut r = PacketReader::new(&resp.payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_attrs()?)
}

pub(super) fn parse_name_response(
    resp: &RawPacket,
) -> Result<Vec<crate::sftp::protocol::NameEntry>, SftpError> {
    if resp.packet_type == SSH_FXP_STATUS {
        let st = parse_status_payload(&resp.payload)?;
        return Err(SftpError::Status {
            code: st.code,
            message: st.message,
        });
    }
    if resp.packet_type != SSH_FXP_NAME {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_NAME (104), got {}",
            resp.packet_type
        )));
    }
    let mut r = PacketReader::new(&resp.payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_name_list()?)
}

/// Allocation-free ASCII case-insensitive comparison matching `str::to_ascii_lowercase().cmp`.
#[inline]
fn cmp_ascii_case_insensitive(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(b.bytes().map(|byte| byte.to_ascii_lowercase()))
}

/// Allocation-free ASCII case-insensitive prefix check.
#[inline]
pub(super) fn starts_with_ascii_case_insensitive(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// Sorts directory entries directories-first, then ASCII case-insensitively with a case-sensitive
/// tie-breaker, without allocating per-comparison lowercase `String`s.
pub(super) fn sort_dir_entries(entries: &mut [SftpDirEntry]) {
    entries.sort_by(|a, b| {
        let a_dir = a.metadata.kind == SftpFileKind::Directory;
        let b_dir = b.metadata.kind == SftpFileKind::Directory;
        b_dir
            .cmp(&a_dir)
            .then_with(|| cmp_ascii_case_insensitive(&a.name, &b.name))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Throttles intermediate [`TransferProgress`] callbacks by time and byte cadence while callers
/// emit initial and completion progress updates unconditionally.
pub(super) struct ProgressThrottle {
    min_interval: Duration,
    byte_cadence: u64,
    last_emitted_at: Instant,
    last_emitted_bytes: u64,
}

impl ProgressThrottle {
    pub(super) fn new(total_bytes: u64, start_bytes: u64) -> Self {
        let byte_cadence = (total_bytes / 64).max(SFTP_PROGRESS_MIN_BYTES);
        Self::with_cadence(
            SFTP_PROGRESS_MIN_INTERVAL,
            byte_cadence,
            start_bytes,
            Instant::now(),
        )
    }

    pub(super) fn with_cadence(
        min_interval: Duration,
        byte_cadence: u64,
        start_bytes: u64,
        now: Instant,
    ) -> Self {
        Self {
            min_interval,
            byte_cadence: byte_cadence.max(1),
            last_emitted_at: now,
            last_emitted_bytes: start_bytes,
        }
    }

    pub(super) fn should_emit(&mut self, current_bytes: u64) -> bool {
        self.should_emit_at(Instant::now(), current_bytes)
    }

    pub(super) fn should_emit_at(&mut self, now: Instant, current_bytes: u64) -> bool {
        let delta = current_bytes.saturating_sub(self.last_emitted_bytes);
        if delta == 0 {
            return false;
        }
        if delta >= self.byte_cadence
            || now.saturating_duration_since(self.last_emitted_at) >= self.min_interval
        {
            self.last_emitted_at = now;
            self.last_emitted_bytes = current_bytes;
            true
        } else {
            false
        }
    }
}

pub(super) fn parse_data_response(resp: &RawPacket) -> Result<&[u8], SftpError> {
    if resp.packet_type == SSH_FXP_STATUS {
        let st = parse_status_payload(&resp.payload)?;
        return Err(SftpError::Status {
            code: st.code,
            message: st.message,
        });
    }
    if resp.packet_type != SSH_FXP_DATA {
        return Err(SftpError::Protocol(format!(
            "expected SSH_FXP_DATA (103), got {}",
            resp.packet_type
        )));
    }
    let mut r = PacketReader::new(&resp.payload);
    let _req_id = r.read_u32()?;
    Ok(r.read_bytes_slice()?)
}

#[derive(Debug)]
pub(super) enum SftpUploadOp {
    EnterDir {
        name: String,
        mode: u32,
    },
    LeaveDir,
    File {
        local_path: PathBuf,
        name: String,
        #[allow(
            dead_code,
            reason = "file size is retained in the upload plan for diagnostics and progress accounting"
        )]
        size: u64,
        mode: u32,
    },
}

#[derive(Debug)]
pub(super) struct SftpUploadPlan {
    pub(super) ops: Vec<SftpUploadOp>,
    pub(super) total_bytes: u64,
    pub(super) total_files: usize,
    pub(super) total_dirs: usize,
    pub(super) first_item_name: String,
}

pub(super) fn build_sftp_upload_plan(
    paths: &[PathBuf],
    cancel: &TransferCancelToken,
) -> Result<SftpUploadPlan, SftpError> {
    let mut ops = Vec::new();
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    let mut total_dirs = 0usize;
    let mut first_item_name = String::new();
    let mut visited_dirs = HashSet::new();

    for root in paths {
        if cancel.is_cancelled() {
            return Err(SftpError::Cancelled);
        }
        collect_sftp_path_ops(
            root,
            0,
            cancel,
            &mut visited_dirs,
            &mut ops,
            &mut total_bytes,
            &mut total_files,
            &mut total_dirs,
            &mut first_item_name,
        )?;
    }

    Ok(SftpUploadPlan {
        ops,
        total_bytes,
        total_files,
        total_dirs,
        first_item_name,
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "recursive upload-plan traversal threads mutable accumulators without extra allocations"
)]
pub(super) fn collect_sftp_path_ops(
    path: &Path,
    depth: usize,
    cancel: &TransferCancelToken,
    visited_dirs: &mut HashSet<PathBuf>,
    ops: &mut Vec<SftpUploadOp>,
    total_bytes: &mut u64,
    total_files: &mut usize,
    total_dirs: &mut usize,
    first_item_name: &mut String,
) -> Result<(), SftpError> {
    if cancel.is_cancelled() {
        return Err(SftpError::Cancelled);
    }
    if depth > MAX_SFTP_UPLOAD_DEPTH {
        tracing::warn!(
            path = %path.display(),
            depth,
            "skipping deeply nested directory during SFTP upload plan"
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
        .ok_or_else(|| SftpError::Protocol(format!("path has no filename: {}", path.display())))?
        .to_string_lossy()
        .into_owned();
    validate_sftp_entry_name(&name)?;

    if meta.is_dir() {
        if let Ok(canon) = std::fs::canonicalize(path)
            && !visited_dirs.insert(canon)
        {
            return Ok(());
        }
        if first_item_name.is_empty() {
            first_item_name.clone_from(&name);
        }
        *total_dirs += 1;
        let mode = local_file_mode(&meta, 0o755);
        ops.push(SftpUploadOp::EnterDir { name, mode });

        let mut children: Vec<PathBuf> = std::fs::read_dir(path)?
            .filter_map(|e| e.ok().map(|de| de.path()))
            .collect();
        children.sort();
        for child in children {
            collect_sftp_path_ops(
                &child,
                depth + 1,
                cancel,
                visited_dirs,
                ops,
                total_bytes,
                total_files,
                total_dirs,
                first_item_name,
            )?;
        }
        ops.push(SftpUploadOp::LeaveDir);
    } else if meta.is_file() {
        if first_item_name.is_empty() {
            first_item_name.clone_from(&name);
        }
        let size = meta.len();
        let mode = local_file_mode(&meta, 0o644);
        *total_bytes = total_bytes.saturating_add(size);
        *total_files += 1;
        ops.push(SftpUploadOp::File {
            local_path: path.to_path_buf(),
            name,
            size,
            mode,
        });
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn local_file_mode(meta: &std::fs::Metadata, _fallback: u32) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o7777
}

#[cfg(not(unix))]
pub(super) fn local_file_mode(_meta: &std::fs::Metadata, fallback: u32) -> u32 {
    fallback
}

fn has_windows_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

pub(super) fn normalize_remote_input(raw: &str) -> String {
    let trimmed = raw.trim();
    if has_windows_drive_prefix(trimmed)
        || (trimmed.starts_with('/') && has_windows_drive_prefix(&trimmed[1..]))
    {
        trimmed.replace('\\', "/")
    } else {
        trimmed.to_string()
    }
}

pub(super) fn is_remote_absolute(path: &str) -> bool {
    path.starts_with('/') || has_windows_drive_prefix(path)
}

pub(super) fn is_remote_root(path: &str) -> bool {
    if path.is_empty() || path == "/" {
        return true;
    }
    let bytes = path.as_bytes();
    // Match `C:`, `C:/`, `/C:`, `/C:/`
    if has_windows_drive_prefix(path) {
        return bytes.len() == 2 || (bytes.len() == 3 && bytes[2] == b'/');
    }
    if bytes.first() == Some(&b'/') && has_windows_drive_prefix(&path[1..]) {
        return bytes.len() == 3 || (bytes.len() == 4 && bytes[3] == b'/');
    }
    false
}

pub(super) fn trim_trailing_remote_slashes(path: &str) -> String {
    if is_remote_root(path) {
        if has_windows_drive_prefix(path) && path.len() == 2 {
            return format!("{path}/");
        }
        if path.starts_with('/') && has_windows_drive_prefix(&path[1..]) && path.len() == 3 {
            return format!("{path}/");
        }
        if path.is_empty() {
            return "/".to_string();
        }
        return path.to_string();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(super) fn remote_parent_dir(path: &str) -> Option<String> {
    let clean = trim_trailing_remote_slashes(path);
    if is_remote_root(&clean) {
        return None;
    }
    let idx = clean.rfind('/')?;
    if idx == 0 {
        return Some("/".to_string());
    }
    let prefix = &clean[..idx];
    if is_remote_root(prefix) {
        return Some(trim_trailing_remote_slashes(prefix));
    }
    Some(prefix.to_string())
}

/// Validates a single remote directory entry filename returned by SFTP `READDIR` before joining
/// it onto a local destination directory.
///
/// Rejects empty names, `.`, `..`, path separators (`/` or `\`), NUL bytes, and any platform
/// non-normal path component (e.g. Windows drive prefixes such as `C:evil`) to prevent path
/// traversal writes outside the user's chosen download directory.
pub fn validate_sftp_entry_name(name: &str) -> Result<(), SftpError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return Err(SftpError::Protocol(format!(
            "unsafe SFTP entry name rejected: {name:?}"
        )));
    }
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(()),
        _ => Err(SftpError::Protocol(format!(
            "unsafe SFTP entry path component rejected: {name:?}"
        ))),
    }
}
