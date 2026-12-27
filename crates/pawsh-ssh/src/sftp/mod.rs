//! Pure-Rust pipelined SFTP v3 client supporting both live-session sharing (`from_live_session`)
//! and standalone connections (`connect_standalone`) over `russh` channels.

pub mod archive;
pub mod client;
pub mod conflict;
pub mod ops;
pub mod protocol;
pub mod remote_edit;
pub mod search;
pub mod sync;

pub use archive::{
    ArchiveFormat, ArchiveOpOutcome, DEFAULT_ARCHIVE_TIMEOUT, build_compress_command,
    build_extract_command, detect_archive_format, escape_posix_arg,
};
pub use client::{
    DEFAULT_SFTP_REQUEST_TIMEOUT, DEFAULT_SFTP_REQUEST_TIMEOUT_SECS, MAX_SFTP_REQUEST_TIMEOUT_SECS,
    MIN_SFTP_REQUEST_TIMEOUT_SECS, ResumableTransferResult, SftpClient, SftpTransferSummary,
    validate_sftp_entry_name,
};
pub use conflict::{
    ConflictDecision, ConflictTargetInfo, TransferConflictPolicy, evaluate_conflict,
    generate_non_colliding_path, generate_renamed_candidate, resolve_local_conflict,
    resolve_local_conflict_async, resolve_remote_conflict,
};
pub use ops::{
    COPY_DATA_CHUNK_BYTES, RemoteCopyMethod, RemoteCopyOutcome, RemoteHashMethod,
    RemoteHashOutcome, SymlinkWireOrder, build_remote_copy_exec_command,
    build_remote_sha256_exec_command, encode_symlink_packet, parse_sha256_stdout,
};
pub use protocol::{
    EXT_CHECK_FILE_HANDLE, EXT_CHECK_FILE_NAME, EXT_COPY_DATA, EXT_POSIX_RENAME, FileAttributes,
    SFTP_PROTOCOL_VERSION, ServerVersion,
};
pub use remote_edit::{
    DEFAULT_REMOTE_EDIT_MAX_BYTES, RemoteEditUploadOutcome, RemoteFileEditSession,
};
pub use search::{
    DEFAULT_SEARCH_MAX_DEPTH, DEFAULT_SEARCH_MAX_FILE_BYTES, DEFAULT_SEARCH_MAX_RESULTS,
    RemoteContentMatch, RemoteSearchMatch, RemoteSearchOptions, RemoteSearchPattern,
    RemoteSearchReport, SimpleRegex, search_remote,
};
pub use sync::{
    CompareEntry, CompareMethod, CompareStatus, DEFAULT_COMPARE_MAX_DEPTH,
    DEFAULT_COMPARE_MAX_ENTRIES, DEFAULT_MTIME_TOLERANCE_SECS, FolderCompareOptions,
    FolderCompareReport, PlannedSyncAction, ScannedEntryMeta, SyncDirection, classify_entry_pair,
    compare_folders, hash_local_file_sha256_async, planned_action_for,
};

use pawsh_core::{SessionId, TransportError};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use thiserror::Error;

/// Error returned by SFTP filesystem and transfer operations.
#[derive(Debug, Error)]
pub enum SftpError {
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SFTP server status {code}: {message}")]
    Status { code: u32, message: String },
    #[error("SFTP protocol error: {0}")]
    Protocol(String),
    #[error("SFTP {op} timed out after {timeout_secs}s")]
    Timeout { op: String, timeout_secs: u64 },
    #[error("transfer cancelled")]
    Cancelled,
    #[error("SFTP session is closed")]
    Closed,
}

impl SftpError {
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Status { code, .. } if *code == protocol::SSH_FX_NO_SUCH_FILE)
    }

    pub fn is_permission_denied(&self) -> bool {
        matches!(self, Self::Status { code, .. } if *code == protocol::SSH_FX_PERMISSION_DENIED)
    }

    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout { .. })
    }
}

/// High-level file entry kind decoded from POSIX mode bits (`S_IFMT`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SftpFileKind {
    File,
    Directory,
    Symlink,
    Other,
}

impl SftpFileKind {
    pub fn from_mode(mode: u32) -> Self {
        match mode & 0o170000 {
            0o040000 => Self::Directory,
            0o100000 => Self::File,
            0o120000 => Self::Symlink,
            _ => Self::Other,
        }
    }
}

/// Normalized remote file/directory metadata returned by `stat` / `lstat` / `ls`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SftpMetadata {
    pub kind: SftpFileKind,
    pub size: u64,
    pub permissions: u32,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub mtime: Option<u64>,
    pub atime: Option<u64>,
}

impl SftpMetadata {
    pub fn from_attrs(attrs: &FileAttributes, longname: Option<&str>) -> Self {
        let permissions = attrs.permissions.unwrap_or(0);
        let kind = if permissions & 0o170000 != 0 {
            SftpFileKind::from_mode(permissions)
        } else if let Some(ln) = longname {
            match ln.as_bytes().first() {
                Some(b'd') => SftpFileKind::Directory,
                Some(b'l') => SftpFileKind::Symlink,
                Some(b'-') => SftpFileKind::File,
                _ => SftpFileKind::Other,
            }
        } else {
            SftpFileKind::Other
        };
        Self {
            kind,
            size: attrs.size.unwrap_or(0),
            permissions: permissions & 0o7777,
            uid: attrs.uid,
            gid: attrs.gid,
            mtime: attrs.mtime.map(u64::from),
            atime: attrs.atime.map(u64::from),
        }
    }

    pub fn is_dir(&self) -> bool {
        self.kind == SftpFileKind::Directory
    }

    pub fn is_file(&self) -> bool {
        self.kind == SftpFileKind::File
    }

    pub fn is_symlink(&self) -> bool {
        self.kind == SftpFileKind::Symlink
    }
}

/// Single entry returned by [`SftpClient::ls`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SftpDirEntry {
    pub name: String,
    pub path: String,
    pub longname: String,
    pub metadata: SftpMetadata,
}

/// Whether an [`SftpClient`] shares an active terminal's SSH session or owns a standalone connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SftpBinding {
    BoundToSession(SessionId),
    Standalone,
}

/// Progress update emitted during SFTP/SCP file upload or download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferProgress {
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub current_item: String,
    pub items_completed: usize,
    pub items_total: usize,
}

impl TransferProgress {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped 0.0..=1.0 progress fraction intentionally narrows to f32 for UI display"
    )]
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            if self.items_total > 0 {
                (self.items_completed as f32 / self.items_total as f32).clamp(0.0, 1.0)
            } else {
                1.0
            }
        } else {
            (self.bytes_transferred as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
        }
    }
}

/// Cheaply cloneable cooperative cancellation token shared by SFTP & SCP transfers.
#[derive(Clone, Debug, Default)]
pub struct TransferCancelToken {
    cancelled: Arc<AtomicBool>,
}

impl TransferCancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    #[inline]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// Joins a remote POSIX parent directory and entry name without producing duplicate slashes.
pub fn join_remote_path(parent: &str, name: &str) -> String {
    if name.starts_with('/') {
        return name.to_string();
    }
    let trimmed = parent.trim_end_matches('/');
    if trimmed.is_empty() {
        format!("/{name}")
    } else {
        format!("{trimmed}/{name}")
    }
}
