//! Pure-Rust MS-RDPEFS (`rdpdr`) Drive Redirection static virtual channel for Pawsh.
//!
//! Exposes a single user-chosen **sandboxed local folder** over `rdpdr` (`SvcProcessor` +
//! `SvcClientProcessor`) with off-UI-thread `tokio::fs` execution, canonical path-jail checks
//! (blocking `..`, NUL, drive letters/ADS `:`, UNC/device prefixes, Windows reserved DOS names,
//! and escaping/dangling symlinks), read-only enforcement (`STATUS_ACCESS_DENIED`), and `1 MiB`
//! bounded I/O chunks.

use ironrdp_core::impl_as_any;
use ironrdp_pdu::gcc::{ChannelName, ChannelOptions};
use ironrdp_pdu::{PduResult, pdu_other_err};
use ironrdp_svc::{CompressionCondition, SvcClientProcessor, SvcMessage, SvcProcessor};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use thiserror::Error;
use tokio::sync::mpsc;

#[path = "rdpdr_fs.rs"]
mod fs;

#[cfg(test)]
use fs::encode_dir_entry;
pub use fs::{RdpdrFsHandler, run_rdpdr_io_worker};

pub const RDPDR_CHANNEL_NAME: ChannelName = ChannelName::from_static(b"rdpdr\0\0\0");
pub const MAX_RDPDR_IO_CHUNK_BYTES: usize = 1024 * 1024;
pub const MAX_RDPDR_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_OPEN_HANDLES: usize = 256;
pub const SHARED_DRIVE_DEVICE_ID: u32 = 1;
pub const DEFAULT_DRIVE_SHARE_NAME: &str = "Pawsh";

pub const RDPDR_CTYP_CORE: u16 = 0x4472;
pub const PAKID_CORE_SERVER_ANNOUNCE: u16 = 0x496E;
pub const PAKID_CORE_CLIENTID_CONFIRM: u16 = 0x4343;
pub const PAKID_CORE_CLIENT_NAME: u16 = 0x434E;
pub const PAKID_CORE_DEVICELIST_ANNOUNCE: u16 = 0x4441;
pub const PAKID_CORE_DEVICE_REPLY: u16 = 0x6472;
pub const PAKID_CORE_DEVICE_IOREQUEST: u16 = 0x4952;
pub const PAKID_CORE_DEVICE_IOCOMPLETION: u16 = 0x4943;
pub const PAKID_CORE_SERVER_CAPABILITY: u16 = 0x5350;
pub const PAKID_CORE_CLIENT_CAPABILITY: u16 = 0x4350;
pub const PAKID_CORE_USER_LOGGEDON: u16 = 0x554C;
pub const RDPDR_DTYP_FILESYSTEM: u32 = 8;

pub const IRP_MJ_CREATE: u32 = 0x00;
pub const IRP_MJ_CLOSE: u32 = 0x02;
pub const IRP_MJ_READ: u32 = 0x03;
pub const IRP_MJ_WRITE: u32 = 0x04;
pub const IRP_MJ_QUERY_INFORMATION: u32 = 0x05;
pub const IRP_MJ_SET_INFORMATION: u32 = 0x06;
pub const IRP_MJ_QUERY_VOLUME_INFORMATION: u32 = 0x0A;
pub const IRP_MJ_SET_VOLUME_INFORMATION: u32 = 0x0B;
pub const IRP_MJ_DIRECTORY_CONTROL: u32 = 0x0C;
pub const IRP_MJ_LOCK_CONTROL: u32 = 0x11;
pub const IRP_MN_QUERY_DIRECTORY: u32 = 0x01;
pub const IRP_MN_NOTIFY_CHANGE_DIRECTORY: u32 = 0x02;

/// MS-RDPEFS §2.2.2.7.1 `GENERAL_CAPS_SET::ioCode1` capability bitflags.
pub const RDPDR_IRP_MJ_CREATE_CAP: u32 = 0x0000_0001;
pub const RDPDR_IRP_MJ_CLEANUP_CAP: u32 = 0x0000_0002;
pub const RDPDR_IRP_MJ_CLOSE_CAP: u32 = 0x0000_0004;
pub const RDPDR_IRP_MJ_READ_CAP: u32 = 0x0000_0008;
pub const RDPDR_IRP_MJ_WRITE_CAP: u32 = 0x0000_0010;
pub const RDPDR_IRP_MJ_FLUSH_BUFFERS_CAP: u32 = 0x0000_0020;
pub const RDPDR_IRP_MJ_SHUTDOWN_CAP: u32 = 0x0000_0040;
pub const RDPDR_IRP_MJ_DEVICE_CONTROL_CAP: u32 = 0x0000_0080;
pub const RDPDR_IRP_MJ_QUERY_VOLUME_INFORMATION_CAP: u32 = 0x0000_0100;
pub const RDPDR_IRP_MJ_SET_VOLUME_INFORMATION_CAP: u32 = 0x0000_0200;
pub const RDPDR_IRP_MJ_QUERY_INFORMATION_CAP: u32 = 0x0000_0400;
pub const RDPDR_IRP_MJ_SET_INFORMATION_CAP: u32 = 0x0000_0800;
pub const RDPDR_IRP_MJ_DIRECTORY_CONTROL_CAP: u32 = 0x0000_1000;
pub const RDPDR_IRP_MJ_LOCK_CONTROL_CAP: u32 = 0x0000_2000;

/// Exact `ioCode1` mask advertising only the IRPs implemented by [`RdpdrFsHandler`].
pub const SUPPORTED_RDPDR_IOCODE1: u32 = RDPDR_IRP_MJ_CREATE_CAP
    | RDPDR_IRP_MJ_CLOSE_CAP
    | RDPDR_IRP_MJ_READ_CAP
    | RDPDR_IRP_MJ_WRITE_CAP
    | RDPDR_IRP_MJ_QUERY_VOLUME_INFORMATION_CAP
    | RDPDR_IRP_MJ_QUERY_INFORMATION_CAP
    | RDPDR_IRP_MJ_DIRECTORY_CONTROL_CAP;

pub const STATUS_SUCCESS: u32 = 0x0000_0000;
pub const STATUS_NO_MORE_FILES: u32 = 0x8000_0006;
pub const STATUS_UNSUCCESSFUL: u32 = 0xC000_0001;
pub const STATUS_NOT_IMPLEMENTED: u32 = 0xC000_0002;
pub const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
pub const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
pub const STATUS_NO_SUCH_FILE: u32 = 0xC000_000F;
pub const STATUS_END_OF_FILE: u32 = 0xC000_0011;
pub const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
pub const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
pub const STATUS_OBJECT_NAME_COLLISION: u32 = 0xC000_0035;
pub const STATUS_FILE_IS_A_DIRECTORY: u32 = 0xC000_00BA;
pub const STATUS_NOT_SUPPORTED: u32 = 0xC000_00BB;
pub const STATUS_NOT_A_DIRECTORY: u32 = 0xC000_0103;

pub const FILE_SUPERSEDE: u32 = 0;
pub const FILE_OPEN: u32 = 1;
pub const FILE_CREATE: u32 = 2;
pub const FILE_OPEN_IF: u32 = 3;
pub const FILE_OVERWRITE: u32 = 4;
pub const FILE_OVERWRITE_IF: u32 = 5;

pub const FILE_DIRECTORY_INFORMATION: u32 = 1;
pub const FILE_FULL_DIRECTORY_INFORMATION: u32 = 2;
pub const FILE_BOTH_DIRECTORY_INFORMATION: u32 = 3;
pub const FILE_BASIC_INFORMATION: u32 = 4;
pub const FILE_STANDARD_INFORMATION: u32 = 5;
pub const FILE_NAMES_INFORMATION: u32 = 12;
pub const FILE_ATTRIBUTE_TAG_INFORMATION: u32 = 35;

pub const FILE_FS_VOLUME_INFORMATION: u32 = 1;
pub const FILE_FS_SIZE_INFORMATION: u32 = 3;
pub const FILE_FS_ATTRIBUTE_INFORMATION: u32 = 5;
pub const FILE_FS_FULL_SIZE_INFORMATION: u32 = 7;

const WRITE_ACCESS_MASK: u32 =
    0x4000_0000 | 0x1000_0000 | 0x0001_0000 | 0x0000_0002 | 0x0000_0004 | 0x0000_0010 | 0x0000_0100;
const RESERVED_DOS_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct RdpDriveRedirectConfig {
    pub enabled: bool,
    pub local_path: String,
    pub share_name: String,
    pub read_only: bool,
}

impl Default for RdpDriveRedirectConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            local_path: String::new(),
            share_name: DEFAULT_DRIVE_SHARE_NAME.to_string(),
            read_only: true,
        }
    }
}

impl RdpDriveRedirectConfig {
    pub fn normalize(&mut self) {
        self.local_path = self.local_path.trim().to_string();
        let cleaned = sanitize_share_name(&self.share_name);
        self.share_name = if cleaned.is_empty() {
            DEFAULT_DRIVE_SHARE_NAME.to_string()
        } else {
            cleaned
        };
    }

    pub fn validate(&self) -> Result<(), RdpdrError> {
        if !self.enabled {
            return Ok(());
        }
        let p = self.local_path.trim();
        if p.is_empty() {
            return Err(RdpdrError::EmptyRootPath);
        }
        if p.contains('\0') {
            return Err(RdpdrError::InvalidPath("NUL byte".to_string()));
        }
        Ok(())
    }

    pub fn preferred_dos_name(&self) -> [u8; 8] {
        let cleaned = sanitize_share_name(&self.share_name);
        let src = if cleaned.is_empty() {
            DEFAULT_DRIVE_SHARE_NAME
        } else {
            &cleaned
        };
        let mut out = [0u8; 8];
        for (dst, byte) in out.iter_mut().take(7).zip(src.bytes()) {
            *dst = byte;
        }
        out
    }
}

fn sanitize_share_name(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(7)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RdpdrError {
    #[error("shared drive folder path is required when drive redirection is enabled")]
    EmptyRootPath,
    #[error("shared drive root does not exist or is not a directory: {0}")]
    InvalidRoot(String),
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("path escapes sandboxed shared drive root")]
    PathEscape,
    #[error("drive is mounted read-only")]
    ReadOnly,
    #[error("malformed MS-RDPEFS PDU: {0}")]
    Protocol(String),
}

/// Strictly sandboxed local directory root enforced on every RDPDR file operation.
#[derive(Clone, Debug)]
pub struct SandboxedDriveRoot {
    canonical_root: PathBuf,
    read_only: bool,
    share_name: String,
}

impl SandboxedDriveRoot {
    pub fn open(
        root: impl AsRef<Path>,
        read_only: bool,
        share_name: impl Into<String>,
    ) -> Result<Self, RdpdrError> {
        let raw = root.as_ref();
        let s = raw.to_string_lossy();
        if s.trim().is_empty() {
            return Err(RdpdrError::EmptyRootPath);
        }
        if s.contains('\0') {
            return Err(RdpdrError::InvalidPath("NUL byte in root".to_string()));
        }
        let canonical_root = std::fs::canonicalize(raw)
            .map_err(|e| RdpdrError::InvalidRoot(format!("{}: {e}", raw.display())))?;
        if !std::fs::metadata(&canonical_root)
            .map_err(|e| RdpdrError::InvalidRoot(format!("{}: {e}", raw.display())))?
            .is_dir()
        {
            return Err(RdpdrError::InvalidRoot(format!(
                "{} is not a directory",
                canonical_root.display()
            )));
        }
        let clean = sanitize_share_name(&share_name.into());
        Ok(Self {
            canonical_root,
            read_only,
            share_name: if clean.is_empty() {
                DEFAULT_DRIVE_SHARE_NAME.to_string()
            } else {
                clean
            },
        })
    }

    pub fn canonical_root(&self) -> &Path {
        &self.canonical_root
    }
    pub const fn is_read_only(&self) -> bool {
        self.read_only
    }
    pub fn share_name(&self) -> &str {
        &self.share_name
    }

    pub fn sanitize_relative_components(rdp_path: &str) -> Result<Vec<String>, RdpdrError> {
        if rdp_path.contains('\0') || rdp_path.chars().any(char::is_control) {
            return Err(RdpdrError::InvalidPath(
                "control or NUL character".to_string(),
            ));
        }
        if rdp_path.contains(':') || rdp_path.starts_with("\\\\") || rdp_path.starts_with("//") {
            return Err(RdpdrError::PathEscape);
        }
        let mut parts = Vec::new();
        for seg in rdp_path.split(['\\', '/']) {
            if seg.is_empty() || seg == "." {
                continue;
            }
            if seg == ".." {
                return Err(RdpdrError::PathEscape);
            }
            let stem = seg.split('.').next().unwrap_or(seg).trim_end();
            if RESERVED_DOS_NAMES
                .iter()
                .any(|&r| stem.eq_ignore_ascii_case(r))
            {
                return Err(RdpdrError::InvalidPath(format!(
                    "reserved DOS device '{seg}'"
                )));
            }
            parts.push(seg.to_string());
        }
        Ok(parts)
    }

    pub fn resolve_existing(&self, rdp_path: &str) -> Result<PathBuf, RdpdrError> {
        let mut cand = self.canonical_root.clone();
        for comp in Self::sanitize_relative_components(rdp_path)? {
            cand.push(comp);
        }
        let resolved = std::fs::canonicalize(&cand).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                if std::fs::symlink_metadata(&cand).is_ok_and(|m| m.file_type().is_symlink()) {
                    RdpdrError::PathEscape
                } else {
                    RdpdrError::InvalidPath(format!("not found: {rdp_path}"))
                }
            } else {
                RdpdrError::PathEscape
            }
        })?;
        resolved
            .starts_with(&self.canonical_root)
            .then_some(resolved)
            .ok_or(RdpdrError::PathEscape)
    }

    /// Resolves an existing path inside the sandbox without following a final symlink component.
    ///
    /// Returns [`RdpdrError::PathEscape`] if any parent escapes `canonical_root` or if the final
    /// component itself is a symlink. Allows the sandbox root itself (`"\\"` / `""`).
    pub fn resolve_existing_no_final_symlink(&self, rdp_path: &str) -> Result<PathBuf, RdpdrError> {
        let parts = Self::sanitize_relative_components(rdp_path)?;
        if parts.is_empty() {
            return Ok(self.canonical_root.clone());
        }
        let mut cur = self.canonical_root.clone();
        for comp in &parts[..parts.len() - 1] {
            let next = cur.join(comp);
            let canon = std::fs::canonicalize(&next).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    if std::fs::symlink_metadata(&next).is_ok_and(|m| m.file_type().is_symlink()) {
                        RdpdrError::PathEscape
                    } else {
                        RdpdrError::InvalidPath(format!("not found: {rdp_path}"))
                    }
                } else {
                    RdpdrError::PathEscape
                }
            })?;
            if !canon.starts_with(&self.canonical_root) {
                return Err(RdpdrError::PathEscape);
            }
            cur = canon;
        }
        let target = cur.join(&parts[parts.len() - 1]);
        let meta = std::fs::symlink_metadata(&target).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                RdpdrError::InvalidPath(format!("not found: {rdp_path}"))
            } else {
                RdpdrError::PathEscape
            }
        })?;
        if meta.file_type().is_symlink() || !target.starts_with(&self.canonical_root) {
            return Err(RdpdrError::PathEscape);
        }
        Ok(target)
    }

    /// Resolves an existing non-root path for destructive operations (`delete_on_close`,
    /// overwrite/truncate) without ever following a final symlink component.
    pub fn resolve_existing_for_delete(&self, rdp_path: &str) -> Result<PathBuf, RdpdrError> {
        if self.read_only {
            return Err(RdpdrError::ReadOnly);
        }
        let parts = Self::sanitize_relative_components(rdp_path)?;
        if parts.is_empty() {
            return Err(RdpdrError::PathEscape);
        }
        self.resolve_existing_no_final_symlink(rdp_path)
    }

    pub fn resolve_for_create(&self, rdp_path: &str) -> Result<PathBuf, RdpdrError> {
        if self.read_only {
            return Err(RdpdrError::ReadOnly);
        }
        let mut cur = self.canonical_root.clone();
        let mut hit_missing = false;
        for comp in Self::sanitize_relative_components(rdp_path)? {
            let next = cur.join(comp);
            if hit_missing {
                cur = next;
                continue;
            }
            match std::fs::symlink_metadata(&next) {
                Ok(_) => {
                    let canon = std::fs::canonicalize(&next).map_err(|_| RdpdrError::PathEscape)?;
                    if !canon.starts_with(&self.canonical_root) {
                        return Err(RdpdrError::PathEscape);
                    }
                    cur = canon;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if !cur.starts_with(&self.canonical_root) {
                        return Err(RdpdrError::PathEscape);
                    }
                    cur = next;
                    hit_missing = true;
                }
                Err(_) => return Err(RdpdrError::PathEscape),
            }
        }
        cur.starts_with(&self.canonical_root)
            .then_some(cur)
            .ok_or(RdpdrError::PathEscape)
    }
}

// --- MS-RDPEFS PDU Codec ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerAnnounceRequest {
    pub version_major: u16,
    pub version_minor: u16,
    pub client_id: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceIoRequest {
    pub device_id: u32,
    pub file_id: u32,
    pub completion_id: u32,
    pub major_function: u32,
    pub minor_function: u32,
    pub payload: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceIoCompletion {
    pub device_id: u32,
    pub completion_id: u32,
    pub io_status: u32,
    pub payload: Vec<u8>,
}

impl DeviceIoCompletion {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16 + self.payload.len());
        put_u16s(&mut out, &[RDPDR_CTYP_CORE, PAKID_CORE_DEVICE_IOCOMPLETION]);
        put_u32s(
            &mut out,
            &[self.device_id, self.completion_id, self.io_status],
        );
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(d: &[u8]) -> Result<Self, RdpdrError> {
        if d.len() < 16
            || u16_le(d, 0)? != RDPDR_CTYP_CORE
            || u16_le(d, 2)? != PAKID_CORE_DEVICE_IOCOMPLETION
        {
            return Err(RdpdrError::Protocol("invalid io completion".to_string()));
        }
        Ok(Self {
            device_id: u32_le(d, 4)?,
            completion_id: u32_le(d, 8)?,
            io_status: u32_le(d, 12)?,
            payload: d[16..].to_vec(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RdpdrCapability {
    pub capability_type: u16,
    pub version: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RdpdrPdu {
    ServerAnnounce(ServerAnnounceRequest),
    ClientIdConfirm {
        version_major: u16,
        version_minor: u16,
        client_id: u32,
    },
    ClientNameRequest {
        computer_name: String,
    },
    ServerCapability(Vec<RdpdrCapability>),
    ClientCapability(Vec<RdpdrCapability>),
    DeviceListAnnounce {
        device_id: u32,
        preferred_dos_name: [u8; 8],
        share_name_utf8: String,
    },
    DeviceReply {
        device_id: u32,
        result_code: u32,
    },
    UserLoggedOn,
    DeviceIoRequest(DeviceIoRequest),
    DeviceIoCompletion(DeviceIoCompletion),
}

impl RdpdrPdu {
    pub fn decode(d: &[u8]) -> Result<Self, RdpdrError> {
        if d.len() < 4 || u16_le(d, 0)? != RDPDR_CTYP_CORE {
            return Err(RdpdrError::Protocol("invalid RDPDR header".to_string()));
        }
        match u16_le(d, 2)? {
            PAKID_CORE_SERVER_ANNOUNCE if d.len() >= 12 => {
                Ok(Self::ServerAnnounce(ServerAnnounceRequest {
                    version_major: u16_le(d, 4)?,
                    version_minor: u16_le(d, 6)?,
                    client_id: u32_le(d, 8)?,
                }))
            }
            PAKID_CORE_CLIENTID_CONFIRM if d.len() >= 12 => Ok(Self::ClientIdConfirm {
                version_major: u16_le(d, 4)?,
                version_minor: u16_le(d, 6)?,
                client_id: u32_le(d, 8)?,
            }),
            PAKID_CORE_CLIENT_NAME if d.len() >= 16 => {
                let end = 16usize
                    .saturating_add(usize::try_from(u32_le(d, 12)?).unwrap_or(0))
                    .min(d.len());
                let computer_name = if u32_le(d, 4)? & 1 != 0 {
                    utf16_dec(&d[16..end])
                } else {
                    String::from_utf8_lossy(&d[16..end])
                        .trim_end_matches('\0')
                        .to_string()
                };
                Ok(Self::ClientNameRequest { computer_name })
            }
            pkt @ (PAKID_CORE_SERVER_CAPABILITY | PAKID_CORE_CLIENT_CAPABILITY) if d.len() >= 8 => {
                let count = usize::from(u16_le(d, 4)?);
                let (mut off, mut caps) = (8, Vec::with_capacity(count.min(32)));
                for _ in 0..count {
                    if off + 8 > d.len() {
                        return Err(RdpdrError::Protocol("truncated cap".to_string()));
                    }
                    let len = usize::from(u16_le(d, off + 2)?);
                    if len < 8 || off + len > d.len() {
                        return Err(RdpdrError::Protocol("bad cap len".to_string()));
                    }
                    caps.push(RdpdrCapability {
                        capability_type: u16_le(d, off)?,
                        version: u32_le(d, off + 4)?,
                        data: d[off + 8..off + len].to_vec(),
                    });
                    off += len;
                }
                Ok(if pkt == PAKID_CORE_SERVER_CAPABILITY {
                    Self::ServerCapability(caps)
                } else {
                    Self::ClientCapability(caps)
                })
            }
            PAKID_CORE_DEVICE_REPLY if d.len() >= 12 => Ok(Self::DeviceReply {
                device_id: u32_le(d, 4)?,
                result_code: u32_le(d, 8)?,
            }),
            PAKID_CORE_USER_LOGGEDON => Ok(Self::UserLoggedOn),
            PAKID_CORE_DEVICE_IOREQUEST if d.len() >= 24 => {
                Ok(Self::DeviceIoRequest(DeviceIoRequest {
                    device_id: u32_le(d, 4)?,
                    file_id: u32_le(d, 8)?,
                    completion_id: u32_le(d, 12)?,
                    major_function: u32_le(d, 16)?,
                    minor_function: u32_le(d, 20)?,
                    payload: d[24..].to_vec(),
                }))
            }
            PAKID_CORE_DEVICE_IOCOMPLETION => {
                Ok(Self::DeviceIoCompletion(DeviceIoCompletion::decode(d)?))
            }
            PAKID_CORE_DEVICELIST_ANNOUNCE if d.len() >= 28 => {
                let mut dos = [0u8; 8];
                dos.copy_from_slice(&d[16..24]);
                let end = 28usize
                    .saturating_add(usize::try_from(u32_le(d, 24)?).unwrap_or(0))
                    .min(d.len());
                Ok(Self::DeviceListAnnounce {
                    device_id: u32_le(d, 12)?,
                    preferred_dos_name: dos,
                    share_name_utf8: String::from_utf8_lossy(&d[28..end])
                        .trim_end_matches('\0')
                        .to_string(),
                })
            }
            other => Err(RdpdrError::Protocol(format!(
                "unsupported/truncated RDPDR 0x{other:04x}"
            ))),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match self {
            Self::ServerAnnounce(r) => {
                put_u16s(
                    &mut out,
                    &[
                        RDPDR_CTYP_CORE,
                        PAKID_CORE_SERVER_ANNOUNCE,
                        r.version_major,
                        r.version_minor,
                    ],
                );
                put_u32(&mut out, r.client_id);
            }
            Self::ClientIdConfirm {
                version_major,
                version_minor,
                client_id,
            } => {
                put_u16s(
                    &mut out,
                    &[
                        RDPDR_CTYP_CORE,
                        PAKID_CORE_CLIENTID_CONFIRM,
                        *version_major,
                        *version_minor,
                    ],
                );
                put_u32(&mut out, *client_id);
            }
            Self::ClientNameRequest { computer_name } => {
                let u = utf16_nul(computer_name);
                put_u16s(&mut out, &[RDPDR_CTYP_CORE, PAKID_CORE_CLIENT_NAME]);
                put_u32s(
                    &mut out,
                    &[1, 0, u32::try_from(u.len()).unwrap_or(u32::MAX)],
                );
                out.extend_from_slice(&u);
            }
            Self::ServerCapability(c) => return encode_caps(PAKID_CORE_SERVER_CAPABILITY, c),
            Self::ClientCapability(c) => return encode_caps(PAKID_CORE_CLIENT_CAPABILITY, c),
            Self::DeviceListAnnounce {
                device_id,
                preferred_dos_name,
                share_name_utf8,
            } => {
                let mut dev = share_name_utf8.as_bytes().to_vec();
                dev.push(0);
                put_u16s(&mut out, &[RDPDR_CTYP_CORE, PAKID_CORE_DEVICELIST_ANNOUNCE]);
                put_u32s(&mut out, &[1, RDPDR_DTYP_FILESYSTEM, *device_id]);
                out.extend_from_slice(preferred_dos_name);
                put_u32(&mut out, u32::try_from(dev.len()).unwrap_or(0));
                out.extend_from_slice(&dev);
            }
            Self::DeviceReply {
                device_id,
                result_code,
            } => {
                put_u16s(&mut out, &[RDPDR_CTYP_CORE, PAKID_CORE_DEVICE_REPLY]);
                put_u32s(&mut out, &[*device_id, *result_code]);
            }
            Self::UserLoggedOn => put_u16s(&mut out, &[RDPDR_CTYP_CORE, PAKID_CORE_USER_LOGGEDON]),
            Self::DeviceIoRequest(r) => {
                put_u16s(&mut out, &[RDPDR_CTYP_CORE, PAKID_CORE_DEVICE_IOREQUEST]);
                put_u32s(
                    &mut out,
                    &[
                        r.device_id,
                        r.file_id,
                        r.completion_id,
                        r.major_function,
                        r.minor_function,
                    ],
                );
                out.extend_from_slice(&r.payload);
            }
            Self::DeviceIoCompletion(c) => return c.encode(),
        }
        out
    }
}

fn encode_caps(packet_id: u16, caps: &[RdpdrCapability]) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    put_u16s(
        &mut out,
        &[
            RDPDR_CTYP_CORE,
            packet_id,
            u16::try_from(caps.len()).unwrap_or(u16::MAX),
            0,
        ],
    );
    for c in caps {
        put_u16s(
            &mut out,
            &[
                c.capability_type,
                u16::try_from(8 + c.data.len()).unwrap_or(u16::MAX),
            ],
        );
        put_u32(&mut out, c.version);
        out.extend_from_slice(&c.data);
    }
    out
}

pub fn default_client_capabilities() -> Vec<RdpdrCapability> {
    let mut general = Vec::with_capacity(36);
    put_u32s(&mut general, &[0, 0]);
    put_u16s(&mut general, &[1, 0x000C]);
    put_u32s(
        &mut general,
        &[SUPPORTED_RDPDR_IOCODE1, 0, 0x0000_0007, 0, 0, 0],
    );
    vec![
        RdpdrCapability {
            capability_type: 1,
            version: 2,
            data: general,
        },
        RdpdrCapability {
            capability_type: 4,
            version: 2,
            data: Vec::new(),
        },
    ]
}

// --- Shared Telemetry & Static Virtual Channel Processor ---

#[derive(Debug, Default)]
pub struct RdpdrSharedState {
    ready: AtomicBool,
    device_announced: AtomicBool,
    open_handles: AtomicU32,
    bytes_read: AtomicU64,
    bytes_written: AtomicU64,
}

impl RdpdrSharedState {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }
    pub fn open_handles(&self) -> u32 {
        self.open_handles.load(Ordering::Acquire)
    }
    pub fn bytes_read(&self) -> u64 {
        self.bytes_read.load(Ordering::Acquire)
    }
    pub fn bytes_written(&self) -> u64 {
        self.bytes_written.load(Ordering::Acquire)
    }
}

#[derive(Debug)]
pub struct PawshRdpdrProcessor {
    client_name: String,
    share_name: String,
    preferred_dos_name: [u8; 8],
    shared: Arc<RdpdrSharedState>,
    io_tx: mpsc::UnboundedSender<DeviceIoRequest>,
    device_list_sent: bool,
}

impl_as_any!(PawshRdpdrProcessor);

impl PawshRdpdrProcessor {
    pub fn new(
        client_name: impl Into<String>,
        config: &RdpDriveRedirectConfig,
        shared: Arc<RdpdrSharedState>,
        io_tx: mpsc::UnboundedSender<DeviceIoRequest>,
    ) -> Self {
        let mut norm = config.clone();
        norm.normalize();
        let preferred_dos_name = norm.preferred_dos_name();
        Self {
            client_name: client_name.into(),
            share_name: norm.share_name,
            preferred_dos_name,
            shared,
            io_tx,
            device_list_sent: false,
        }
    }

    fn announce_drive(&mut self) -> SvcMessage {
        self.device_list_sent = true;
        self.shared.device_announced.store(true, Ordering::Release);
        SvcMessage::from(
            RdpdrPdu::DeviceListAnnounce {
                device_id: SHARED_DRIVE_DEVICE_ID,
                preferred_dos_name: self.preferred_dos_name,
                share_name_utf8: self.share_name.clone(),
            }
            .encode(),
        )
    }
}

impl SvcProcessor for PawshRdpdrProcessor {
    fn channel_name(&self) -> ChannelName {
        RDPDR_CHANNEL_NAME
    }
    fn compression_condition(&self) -> CompressionCondition {
        CompressionCondition::WhenRdpDataIsCompressed
    }
    fn channel_options(&self) -> ChannelOptions {
        ChannelOptions::INITIALIZED | ChannelOptions::ENCRYPT_RDP | ChannelOptions::COMPRESS_RDP
    }
    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_RDPDR_MESSAGE_BYTES)
    }

    fn process(&mut self, payload: &[u8]) -> PduResult<Vec<SvcMessage>> {
        let pdu =
            RdpdrPdu::decode(payload).map_err(|err| pdu_other_err!("rdpdr decode", source: err))?;
        match pdu {
            RdpdrPdu::ServerAnnounce(a) => Ok(vec![
                SvcMessage::from(
                    RdpdrPdu::ClientIdConfirm {
                        version_major: 1,
                        version_minor: a.version_minor.min(0x000C),
                        client_id: a.client_id,
                    }
                    .encode(),
                ),
                SvcMessage::from(
                    RdpdrPdu::ClientNameRequest {
                        computer_name: self.client_name.clone(),
                    }
                    .encode(),
                ),
            ]),
            RdpdrPdu::ServerCapability(_) => {
                let mut out = vec![SvcMessage::from(
                    RdpdrPdu::ClientCapability(default_client_capabilities()).encode(),
                )];
                if !self.device_list_sent {
                    out.push(self.announce_drive());
                }
                Ok(out)
            }
            RdpdrPdu::UserLoggedOn if !self.device_list_sent => Ok(vec![self.announce_drive()]),
            RdpdrPdu::DeviceReply {
                device_id: SHARED_DRIVE_DEVICE_ID,
                result_code: STATUS_SUCCESS,
            } => {
                self.shared.ready.store(true, Ordering::Release);
                tracing::info!(share = %self.share_name, "RDPDR redirected drive mounted");
                Ok(Vec::new())
            }
            RdpdrPdu::DeviceIoRequest(req) => {
                let (did, cid) = (req.device_id, req.completion_id);
                if self.io_tx.send(req).is_err() {
                    let fail = DeviceIoCompletion {
                        device_id: did,
                        completion_id: cid,
                        io_status: STATUS_UNSUCCESSFUL,
                        payload: Vec::new(),
                    };
                    return Ok(vec![SvcMessage::from(fail.encode())]);
                }
                Ok(Vec::new())
            }
            _ => Ok(Vec::new()),
        }
    }
}

impl SvcClientProcessor for PawshRdpdrProcessor {}

// --- Wire Helpers ---

fn put_u16s(out: &mut Vec<u8>, vals: &[u16]) {
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}
fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}
fn put_u32s(out: &mut Vec<u8>, vals: &[u32]) {
    for &v in vals {
        put_u32(out, v);
    }
}
fn put_u64s(out: &mut Vec<u8>, vals: &[u64]) {
    for &v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
}
fn prefix_u32_len(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + body.len());
    put_u32(&mut out, u32::try_from(body.len()).unwrap_or(0));
    out.extend_from_slice(body);
    out
}
fn u16_le(d: &[u8], o: usize) -> Result<u16, RdpdrError> {
    d.get(o..o + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
        .ok_or_else(|| RdpdrError::Protocol("EOF u16".to_string()))
}
fn u32_le(d: &[u8], o: usize) -> Result<u32, RdpdrError> {
    d.get(o..o + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| RdpdrError::Protocol("EOF u32".to_string()))
}
fn u64_le(d: &[u8], o: usize) -> Result<u64, RdpdrError> {
    let s = d
        .get(o..o + 8)
        .ok_or_else(|| RdpdrError::Protocol("EOF u64".to_string()))?;
    let mut b = [0u8; 8];
    b.copy_from_slice(s);
    Ok(u64::from_le_bytes(b))
}
fn utf16_raw(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 2);
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}
fn utf16_nul(s: &str) -> Vec<u8> {
    let mut o = utf16_raw(s);
    o.extend_from_slice(&0u16.to_le_bytes());
    o
}
fn utf16_dec(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&p| u16::from_le_bytes(p))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
#[path = "rdpdr_tests.rs"]
mod tests;
