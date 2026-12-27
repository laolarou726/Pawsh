//! Off-UI-thread async filesystem I/O worker (`tokio::fs`) and MS-FSCC file/directory wire
//! encoders for the pure-Rust `rdpdr` static virtual channel.

use super::{
    DeviceIoCompletion, DeviceIoRequest, FILE_ATTRIBUTE_TAG_INFORMATION, FILE_BASIC_INFORMATION,
    FILE_BOTH_DIRECTORY_INFORMATION, FILE_CREATE, FILE_DIRECTORY_INFORMATION,
    FILE_FS_ATTRIBUTE_INFORMATION, FILE_FS_FULL_SIZE_INFORMATION, FILE_FS_SIZE_INFORMATION,
    FILE_FS_VOLUME_INFORMATION, FILE_FULL_DIRECTORY_INFORMATION, FILE_NAMES_INFORMATION, FILE_OPEN,
    FILE_OPEN_IF, FILE_OVERWRITE, FILE_OVERWRITE_IF, FILE_STANDARD_INFORMATION, FILE_SUPERSEDE,
    IRP_MJ_CLOSE, IRP_MJ_CREATE, IRP_MJ_DIRECTORY_CONTROL, IRP_MJ_LOCK_CONTROL,
    IRP_MJ_QUERY_INFORMATION, IRP_MJ_QUERY_VOLUME_INFORMATION, IRP_MJ_READ, IRP_MJ_SET_INFORMATION,
    IRP_MJ_SET_VOLUME_INFORMATION, IRP_MJ_WRITE, IRP_MN_NOTIFY_CHANGE_DIRECTORY,
    IRP_MN_QUERY_DIRECTORY, MAX_OPEN_HANDLES, MAX_RDPDR_IO_CHUNK_BYTES, RdpdrError,
    RdpdrSharedState, SHARED_DRIVE_DEVICE_ID, STATUS_ACCESS_DENIED, STATUS_END_OF_FILE,
    STATUS_FILE_IS_A_DIRECTORY, STATUS_INVALID_HANDLE, STATUS_INVALID_PARAMETER,
    STATUS_NO_MORE_FILES, STATUS_NO_SUCH_FILE, STATUS_NOT_A_DIRECTORY, STATUS_NOT_IMPLEMENTED,
    STATUS_NOT_SUPPORTED, STATUS_OBJECT_NAME_COLLISION, STATUS_OBJECT_NAME_NOT_FOUND,
    STATUS_SUCCESS, STATUS_UNSUCCESSFUL, SandboxedDriveRoot, WRITE_ACCESS_MASK, prefix_u32_len,
    put_u32, put_u32s, put_u64s, u32_le, u64_le, utf16_dec, utf16_raw,
};
use ironrdp_svc::SvcMessage;
use std::collections::HashMap;
use std::fs::Metadata;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::mpsc;

struct OpenEntry {
    rel_path: String,
    file: Option<tokio::fs::File>,
    writable: bool,
    is_dir: bool,
    delete_on_close: bool,
    dir_entries: Option<Vec<(String, PathBuf)>>,
    dir_cursor: usize,
}

pub struct RdpdrFsHandler {
    root: SandboxedDriveRoot,
    shared: Arc<RdpdrSharedState>,
    next_file_id: u32,
    handles: HashMap<u32, OpenEntry>,
}

impl RdpdrFsHandler {
    pub fn new(root: SandboxedDriveRoot, shared: Arc<RdpdrSharedState>) -> Self {
        Self {
            root,
            shared,
            next_file_id: 1,
            handles: HashMap::new(),
        }
    }

    pub async fn handle_io_request(&mut self, req: DeviceIoRequest) -> DeviceIoCompletion {
        let res: Result<(u32, Vec<u8>), u32> = if req.device_id == SHARED_DRIVE_DEVICE_ID {
            match req.major_function {
                IRP_MJ_CREATE => self
                    .handle_create(&req.payload)
                    .await
                    .map(|p| (STATUS_SUCCESS, p)),
                IRP_MJ_CLOSE => self
                    .handle_close(req.file_id)
                    .await
                    .map(|p| (STATUS_SUCCESS, p)),
                IRP_MJ_READ => self
                    .handle_read(req.file_id, &req.payload)
                    .await
                    .map(|p| (STATUS_SUCCESS, p)),
                IRP_MJ_WRITE => self
                    .handle_write(req.file_id, &req.payload)
                    .await
                    .map(|p| (STATUS_SUCCESS, p)),
                IRP_MJ_QUERY_INFORMATION => self
                    .handle_query_info(req.file_id, &req.payload)
                    .await
                    .map(|p| (STATUS_SUCCESS, p)),
                IRP_MJ_SET_INFORMATION | IRP_MJ_SET_VOLUME_INFORMATION => {
                    Err(if self.root.is_read_only() {
                        STATUS_ACCESS_DENIED
                    } else {
                        STATUS_NOT_SUPPORTED
                    })
                }
                IRP_MJ_QUERY_VOLUME_INFORMATION => self
                    .handle_query_vol(&req.payload)
                    .map(|p| (STATUS_SUCCESS, p)),
                IRP_MJ_DIRECTORY_CONTROL => {
                    self.handle_dir_control(req.file_id, req.minor_function, &req.payload)
                        .await
                }
                IRP_MJ_LOCK_CONTROL => Ok((STATUS_SUCCESS, Vec::new())),
                _ => Err(STATUS_NOT_SUPPORTED),
            }
        } else {
            Err(STATUS_NO_SUCH_FILE)
        };
        let (io_status, payload) = res.unwrap_or_else(|st| (st, Vec::new()));
        DeviceIoCompletion {
            device_id: req.device_id,
            completion_id: req.completion_id,
            io_status,
            payload,
        }
    }

    async fn handle_create(&mut self, p: &[u8]) -> Result<Vec<u8>, u32> {
        if p.len() < 32 {
            return Err(STATUS_INVALID_PARAMETER);
        }
        if self.handles.len() >= MAX_OPEN_HANDLES {
            return Err(STATUS_UNSUCCESSFUL);
        }
        let (access, disp, opts) = (
            u32_le(p, 0).unwrap_or(0),
            u32_le(p, 20).unwrap_or(FILE_OPEN),
            u32_le(p, 24).unwrap_or(0),
        );
        let plen = usize::try_from(u32_le(p, 28).unwrap_or(0)).unwrap_or(0);
        let rel = utf16_dec(&p[32..32usize.saturating_add(plen).min(p.len())]);

        let may_create = matches!(
            disp,
            FILE_CREATE | FILE_OPEN_IF | FILE_OVERWRITE_IF | FILE_SUPERSEDE
        );
        let wants_write = (access & WRITE_ACCESS_MASK) != 0
            || (opts & 0x1000) != 0
            || may_create
            || disp == FILE_OVERWRITE;
        if self.root.is_read_only() && wants_write {
            return Err(STATUS_ACCESS_DENIED);
        }

        let want_dir = (opts & 0x0001) != 0;
        let want_file = (opts & 0x0040) != 0;
        let delete_on_close = (opts & 0x1000) != 0;
        let root = self.root.clone();
        let rel_for_open = rel.clone();
        let opened = tokio::task::spawn_blocking(move || {
            open_or_create_target(
                &root,
                &rel_for_open,
                disp,
                want_dir,
                want_file,
                may_create,
                wants_write,
            )
        })
        .await
        .map_err(|err| {
            tracing::warn!(error = %err, "RDPDR IRP_MJ_CREATE blocking task failed");
            STATUS_UNSUCCESSFUL
        })??;
        let fid = self.alloc_file_id();
        self.handles.insert(
            fid,
            OpenEntry {
                rel_path: rel,
                file: opened.file.map(tokio::fs::File::from_std),
                writable: opened.writable,
                is_dir: opened.is_dir,
                delete_on_close,
                dir_entries: None,
                dir_cursor: 0,
            },
        );
        self.sync_handles();
        let mut out = Vec::with_capacity(5);
        put_u32(&mut out, fid);
        out.push(opened.info_code);
        Ok(out)
    }

    async fn handle_close(&mut self, file_id: u32) -> Result<Vec<u8>, u32> {
        let entry = self.handles.remove(&file_id).ok_or(STATUS_INVALID_HANDLE)?;
        self.sync_handles();
        let OpenEntry {
            rel_path,
            file,
            is_dir,
            delete_on_close,
            ..
        } = entry;
        // Close the open descriptor before attempting any unlink/rmdir.
        drop(file);
        if delete_on_close {
            if self.root.is_read_only() {
                tracing::warn!(
                    rel_path = %rel_path,
                    "RDPDR delete_on_close rejected on read-only share"
                );
                return Err(STATUS_ACCESS_DENIED);
            }
            let root = self.root.clone();
            tokio::task::spawn_blocking(move || {
                let target = root.resolve_existing_for_delete(&rel_path).map_err(|err| {
                    tracing::warn!(
                        rel_path = %rel_path,
                        error = %err,
                        "RDPDR delete_on_close blocked by sandbox validation"
                    );
                    match err {
                        RdpdrError::ReadOnly | RdpdrError::PathEscape => STATUS_ACCESS_DENIED,
                        _ => STATUS_OBJECT_NAME_NOT_FOUND,
                    }
                })?;
                let meta = std::fs::symlink_metadata(&target).map_err(|err| {
                    tracing::warn!(
                        path = %target.display(),
                        error = %err,
                        "RDPDR delete_on_close symlink_metadata check failed"
                    );
                    io_err_to_ntstatus(&err)
                })?;
                if meta.file_type().is_symlink() {
                    tracing::warn!(
                        path = %target.display(),
                        "RDPDR delete_on_close refused to follow symlink"
                    );
                    return Err(STATUS_ACCESS_DENIED);
                }
                let remove_res = if is_dir {
                    std::fs::remove_dir(&target)
                } else {
                    std::fs::remove_file(&target)
                };
                if let Err(err) = remove_res {
                    tracing::warn!(
                        path = %target.display(),
                        is_dir,
                        error = %err,
                        "RDPDR delete_on_close failed"
                    );
                    return Err(io_err_to_ntstatus(&err));
                }
                Ok(())
            })
            .await
            .map_err(|err| {
                tracing::warn!(error = %err, "RDPDR delete_on_close blocking task failed");
                STATUS_UNSUCCESSFUL
            })??;
        }
        Ok(vec![0u8; 5])
    }

    async fn handle_read(&mut self, file_id: u32, p: &[u8]) -> Result<Vec<u8>, u32> {
        if p.len() < 12 {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let entry = self
            .handles
            .get_mut(&file_id)
            .ok_or(STATUS_INVALID_HANDLE)?;
        if entry.is_dir {
            return Err(STATUS_FILE_IS_A_DIRECTORY);
        }
        let want = usize::try_from(u32_le(p, 0).unwrap_or(0))
            .unwrap_or(0)
            .min(MAX_RDPDR_IO_CHUNK_BYTES);
        let file = entry.file.as_mut().ok_or(STATUS_INVALID_HANDLE)?;
        file.seek(SeekFrom::Start(u64_le(p, 4).unwrap_or(0)))
            .await
            .map_err(|_| STATUS_END_OF_FILE)?;
        let (mut buf, mut total) = (vec![0u8; want], 0);
        while total < want {
            match file
                .read(&mut buf[total..])
                .await
                .map_err(|_| STATUS_UNSUCCESSFUL)?
            {
                0 => break,
                n => total += n,
            }
        }
        self.shared
            .bytes_read
            .fetch_add(u64::try_from(total).unwrap_or(0), Ordering::AcqRel);
        Ok(prefix_u32_len(&buf[..total]))
    }

    async fn handle_write(&mut self, file_id: u32, p: &[u8]) -> Result<Vec<u8>, u32> {
        if self.root.is_read_only() {
            return Err(STATUS_ACCESS_DENIED);
        }
        if p.len() < 32 {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let entry = self
            .handles
            .get_mut(&file_id)
            .ok_or(STATUS_INVALID_HANDLE)?;
        if entry.is_dir {
            return Err(STATUS_FILE_IS_A_DIRECTORY);
        }
        if !entry.writable {
            return Err(STATUS_ACCESS_DENIED);
        }
        let declared = usize::try_from(u32_le(p, 0).unwrap_or(0)).unwrap_or(0);
        if declared > MAX_RDPDR_IO_CHUNK_BYTES {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let n = declared.min(p.len().saturating_sub(32));
        let file = entry.file.as_mut().ok_or(STATUS_INVALID_HANDLE)?;
        file.seek(SeekFrom::Start(u64_le(p, 4).unwrap_or(0)))
            .await
            .map_err(|_| STATUS_UNSUCCESSFUL)?;
        file.write_all(&p[32..32 + n])
            .await
            .map_err(|_| STATUS_UNSUCCESSFUL)?;
        file.flush().await.map_err(|_| STATUS_UNSUCCESSFUL)?;
        self.shared
            .bytes_written
            .fetch_add(u64::try_from(n).unwrap_or(0), Ordering::AcqRel);
        let mut out = Vec::with_capacity(5);
        put_u32(&mut out, u32::try_from(n).unwrap_or(0));
        out.push(0);
        Ok(out)
    }

    async fn handle_query_info(&self, file_id: u32, p: &[u8]) -> Result<Vec<u8>, u32> {
        if p.len() < 4 {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let entry = self.handles.get(&file_id).ok_or(STATUS_INVALID_HANDLE)?;
        let meta = if let Some(ref file) = entry.file {
            file.metadata()
                .await
                .map_err(|_| STATUS_OBJECT_NAME_NOT_FOUND)?
        } else {
            let root = self.root.clone();
            let rel_path = entry.rel_path.clone();
            tokio::task::spawn_blocking(move || {
                let target = root
                    .resolve_existing_no_final_symlink(&rel_path)
                    .map_err(|err| match err {
                        RdpdrError::ReadOnly | RdpdrError::PathEscape => STATUS_ACCESS_DENIED,
                        _ => STATUS_OBJECT_NAME_NOT_FOUND,
                    })?;
                let meta =
                    std::fs::symlink_metadata(&target).map_err(|_| STATUS_OBJECT_NAME_NOT_FOUND)?;
                if meta.file_type().is_symlink() {
                    return Err(STATUS_ACCESS_DENIED);
                }
                Ok(meta)
            })
            .await
            .map_err(|_| STATUS_UNSUCCESSFUL)??
        };
        let body = match u32_le(p, 0).unwrap_or(0) {
            FILE_BASIC_INFORMATION => encode_file_basic_info(&meta, self.root.is_read_only()),
            FILE_STANDARD_INFORMATION => encode_file_standard_info(&meta),
            FILE_ATTRIBUTE_TAG_INFORMATION => {
                let mut b = Vec::with_capacity(8);
                put_u32s(&mut b, &[file_attrs(&meta, self.root.is_read_only()), 0]);
                b
            }
            _ => return Err(STATUS_NOT_SUPPORTED),
        };
        Ok(prefix_u32_len(&body))
    }

    fn handle_query_vol(&self, p: &[u8]) -> Result<Vec<u8>, u32> {
        if p.len() < 4 {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let mut b = Vec::with_capacity(48);
        match u32_le(p, 0).unwrap_or(0) {
            FILE_FS_VOLUME_INFORMATION => {
                let label = utf16_raw(self.root.share_name());
                put_u64s(&mut b, &[to_filetime(SystemTime::now())]);
                put_u32s(
                    &mut b,
                    &[0x5041_5753, u32::try_from(label.len()).unwrap_or(0)],
                );
                b.extend_from_slice(&[0, 0]);
                b.extend_from_slice(&label);
            }
            FILE_FS_SIZE_INFORMATION => {
                put_u64s(&mut b, &[1_048_576, 524_288]);
                put_u32s(&mut b, &[8, 512]);
            }
            FILE_FS_FULL_SIZE_INFORMATION => {
                put_u64s(&mut b, &[1_048_576, 524_288, 524_288]);
                put_u32s(&mut b, &[8, 512]);
            }
            FILE_FS_ATTRIBUTE_INFORMATION => {
                let fs = utf16_raw("FAT32");
                let attrs = 3u32
                    | if self.root.is_read_only() {
                        0x0008_0000
                    } else {
                        0
                    };
                put_u32s(&mut b, &[attrs, 255, u32::try_from(fs.len()).unwrap_or(0)]);
                b.extend_from_slice(&fs);
            }
            _ => return Err(STATUS_NOT_SUPPORTED),
        }
        Ok(prefix_u32_len(&b))
    }

    async fn handle_dir_control(
        &mut self,
        file_id: u32,
        minor: u32,
        p: &[u8],
    ) -> Result<(u32, Vec<u8>), u32> {
        if minor != IRP_MN_QUERY_DIRECTORY {
            return Err(if minor == IRP_MN_NOTIFY_CHANGE_DIRECTORY {
                STATUS_NOT_IMPLEMENTED
            } else {
                STATUS_NOT_SUPPORTED
            });
        }
        if p.len() < 32 {
            return Err(STATUS_INVALID_PARAMETER);
        }
        let (class, initial) = (u32_le(p, 0).unwrap_or(0), p[4] != 0);
        let plen = usize::try_from(u32_le(p, 5).unwrap_or(0)).unwrap_or(0);
        let raw_pat = utf16_dec(&p[32..32usize.saturating_add(plen).min(p.len())]);

        let entry = self
            .handles
            .get_mut(&file_id)
            .ok_or(STATUS_INVALID_HANDLE)?;
        if !entry.is_dir {
            return Err(STATUS_NOT_A_DIRECTORY);
        }
        if initial || entry.dir_entries.is_none() {
            let (rel_path, root, pat) = (
                entry.rel_path.clone(),
                self.root.clone(),
                raw_pat
                    .rsplit(['\\', '/'])
                    .next()
                    .unwrap_or("*")
                    .to_string(),
            );
            let scanned = tokio::task::spawn_blocking(move || {
                let dir =
                    root.resolve_existing_no_final_symlink(&rel_path)
                        .map_err(|err| match err {
                            RdpdrError::ReadOnly | RdpdrError::PathEscape => STATUS_ACCESS_DENIED,
                            _ => STATUS_OBJECT_NAME_NOT_FOUND,
                        })?;
                Ok::<_, u32>(scan_dir(&dir, root.canonical_root(), &pat))
            })
            .await
            .map_err(|_| STATUS_UNSUCCESSFUL)??;
            entry.dir_entries = Some(scanned);
            entry.dir_cursor = 0;
        }
        let (name, meta) = loop {
            let Some((name, full)) = entry
                .dir_entries
                .as_ref()
                .and_then(|e| e.get(entry.dir_cursor))
                .cloned()
            else {
                return Ok((STATUS_NO_MORE_FILES, vec![0u8; 5]));
            };
            entry.dir_cursor += 1;
            if let Ok(m) = tokio::fs::symlink_metadata(&full).await
                && !m.file_type().is_symlink()
            {
                break (name, m);
            }
        };
        let body = encode_dir_entry(class, &name, &meta, self.root.is_read_only())
            .ok_or(STATUS_NOT_SUPPORTED)?;
        Ok((STATUS_SUCCESS, prefix_u32_len(&body)))
    }

    fn sync_handles(&self) {
        self.shared.open_handles.store(
            u32::try_from(self.handles.len()).unwrap_or(u32::MAX),
            Ordering::Release,
        );
    }

    fn alloc_file_id(&mut self) -> u32 {
        loop {
            let id = self.next_file_id;
            self.next_file_id = self.next_file_id.wrapping_add(1).max(1);
            if !self.handles.contains_key(&id) {
                return id;
            }
        }
    }
}

struct OpenedTarget {
    info_code: u8,
    is_dir: bool,
    file: Option<std::fs::File>,
    writable: bool,
}

#[cfg(unix)]
fn configure_nofollow(opts: &mut std::fs::OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt as _;

    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
    ))]
    const O_NOFOLLOW: Option<i32> = Some(0x0100);
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64",
            target_arch = "riscv32",
            target_arch = "s390x",
            target_arch = "loongarch64",
        )
    ))]
    const O_NOFOLLOW: Option<i32> = Some(0o0400000);
    #[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
    const O_NOFOLLOW: Option<i32> = Some(0o0100000);
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
        all(
            target_os = "linux",
            any(
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "riscv64",
                target_arch = "riscv32",
                target_arch = "s390x",
                target_arch = "loongarch64",
                target_arch = "aarch64",
                target_arch = "arm",
            )
        )
    )))]
    const O_NOFOLLOW: Option<i32> = None;

    if let Some(flag) = O_NOFOLLOW {
        opts.custom_flags(flag);
    }
}

#[cfg(not(unix))]
fn configure_nofollow(_opts: &mut std::fs::OpenOptions) {}

fn io_err_to_ntstatus(err: &std::io::Error) -> u32 {
    match err.kind() {
        std::io::ErrorKind::PermissionDenied => STATUS_ACCESS_DENIED,
        std::io::ErrorKind::NotFound => STATUS_OBJECT_NAME_NOT_FOUND,
        _ => STATUS_UNSUCCESSFUL,
    }
}

fn open_existing_regular_file(
    path: &Path,
    read_only: bool,
    wants_write: bool,
) -> Result<(std::fs::File, bool), u32> {
    if read_only {
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true);
        configure_nofollow(&mut opts);
        let file = opts.open(path).map_err(|_| STATUS_ACCESS_DENIED)?;
        return Ok((file, false));
    }
    let mut rw_opts = std::fs::OpenOptions::new();
    rw_opts.read(true).write(true);
    configure_nofollow(&mut rw_opts);
    match rw_opts.open(path) {
        Ok(file) => Ok((file, true)),
        Err(err) if !wants_write && err.kind() == std::io::ErrorKind::PermissionDenied => {
            let mut ro_opts = std::fs::OpenOptions::new();
            ro_opts.read(true);
            configure_nofollow(&mut ro_opts);
            let file = ro_opts.open(path).map_err(|_| STATUS_ACCESS_DENIED)?;
            Ok((file, false))
        }
        Err(_) => Err(STATUS_ACCESS_DENIED),
    }
}

fn open_or_create_target(
    root: &SandboxedDriveRoot,
    rel: &str,
    disp: u32,
    want_dir: bool,
    want_file: bool,
    may_create: bool,
    wants_write: bool,
) -> Result<OpenedTarget, u32> {
    let resolved = if may_create {
        root.resolve_for_create(rel)
    } else {
        root.resolve_existing(rel)
    }
    .map_err(|err| match err {
        RdpdrError::ReadOnly | RdpdrError::PathEscape => STATUS_ACCESS_DENIED,
        _ => STATUS_OBJECT_NAME_NOT_FOUND,
    })?;

    let existing = match std::fs::symlink_metadata(&resolved) {
        Ok(m) if m.file_type().is_symlink() => return Err(STATUS_ACCESS_DENIED),
        Ok(m) => Some(m),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(STATUS_ACCESS_DENIED),
    };

    match (disp, existing) {
        (FILE_OPEN | FILE_OPEN_IF, Some(m)) => {
            if want_dir && !m.is_dir() {
                return Err(STATUS_NOT_A_DIRECTORY);
            }
            if want_file && m.is_dir() {
                return Err(STATUS_FILE_IS_A_DIRECTORY);
            }
            if m.is_dir() {
                return Ok(OpenedTarget {
                    info_code: 1,
                    is_dir: true,
                    file: None,
                    writable: false,
                });
            }
            let (file, writable) =
                open_existing_regular_file(&resolved, root.is_read_only(), wants_write)?;
            if file.metadata().is_ok_and(|fm| fm.is_dir()) {
                return Err(STATUS_FILE_IS_A_DIRECTORY);
            }
            Ok(OpenedTarget {
                info_code: 1,
                is_dir: false,
                file: Some(file),
                writable,
            })
        }
        (FILE_OPEN | FILE_OVERWRITE, None) => Err(STATUS_OBJECT_NAME_NOT_FOUND),
        (FILE_CREATE, Some(_)) => Err(STATUS_OBJECT_NAME_COLLISION),
        (FILE_CREATE | FILE_OPEN_IF | FILE_OVERWRITE_IF | FILE_SUPERSEDE, None) => {
            if let Some(parent) = resolved.parent() {
                let canon_parent =
                    std::fs::canonicalize(parent).map_err(|_| STATUS_ACCESS_DENIED)?;
                if !canon_parent.starts_with(root.canonical_root()) {
                    return Err(STATUS_ACCESS_DENIED);
                }
            }
            if want_dir {
                std::fs::create_dir(&resolved).map_err(|_| STATUS_ACCESS_DENIED)?;
                Ok(OpenedTarget {
                    info_code: 2,
                    is_dir: true,
                    file: None,
                    writable: false,
                })
            } else {
                let mut opts = std::fs::OpenOptions::new();
                opts.read(true).write(true).create_new(true);
                configure_nofollow(&mut opts);
                let file = opts.open(&resolved).map_err(|_| STATUS_ACCESS_DENIED)?;
                Ok(OpenedTarget {
                    info_code: 2,
                    is_dir: false,
                    file: Some(file),
                    writable: true,
                })
            }
        }
        (FILE_OVERWRITE | FILE_OVERWRITE_IF | FILE_SUPERSEDE, Some(m)) => {
            if m.is_dir() {
                return Err(STATUS_FILE_IS_A_DIRECTORY);
            }
            // Re-validate destructive truncate/overwrite without following a final symlink.
            let target = root
                .resolve_existing_for_delete(rel)
                .map_err(|_| STATUS_ACCESS_DENIED)?;
            let mut opts = std::fs::OpenOptions::new();
            opts.read(true).write(true).truncate(true);
            configure_nofollow(&mut opts);
            let file = opts.open(&target).map_err(|_| STATUS_ACCESS_DENIED)?;
            Ok(OpenedTarget {
                info_code: if disp == FILE_SUPERSEDE { 0 } else { 3 },
                is_dir: false,
                file: Some(file),
                writable: true,
            })
        }
        _ => Err(STATUS_INVALID_PARAMETER),
    }
}

pub async fn run_rdpdr_io_worker(
    root: SandboxedDriveRoot,
    shared: Arc<RdpdrSharedState>,
    mut io_rx: mpsc::UnboundedReceiver<DeviceIoRequest>,
    resp_tx: mpsc::UnboundedSender<SvcMessage>,
) {
    let mut handler = RdpdrFsHandler::new(root, shared);
    while let Some(req) = io_rx.recv().await {
        let comp = handler.handle_io_request(req).await;
        if resp_tx.send(SvcMessage::from(comp.encode())).is_err() {
            break;
        }
    }
}

fn scan_dir(dir: &Path, canonical_root: &Path, pattern: &str) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in rd.flatten() {
        let Ok(meta) = std::fs::symlink_metadata(item.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let Ok(canon) = std::fs::canonicalize(item.path()) else {
            continue;
        };
        if !canon.starts_with(canonical_root) {
            continue;
        }
        let name = item.file_name().to_string_lossy().into_owned();
        if wildcard_matches(pattern, &name) {
            out.push((name, canon));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn wildcard_matches(pattern: &str, candidate: &str) -> bool {
    if pattern.is_empty() || pattern == "*" || pattern == "*.*" {
        return true;
    }
    let pat: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let txt: Vec<char> = candidate.to_ascii_lowercase().chars().collect();
    let (mut p, mut t, mut sp, mut st) = (0, 0, None, 0);
    while t < txt.len() {
        if p < pat.len() && (pat[p] == '?' || pat[p] == txt[t]) {
            p += 1;
            t += 1;
        } else if p < pat.len() && pat[p] == '*' {
            sp = Some(p);
            st = t;
            p += 1;
        } else if let Some(star) = sp {
            p = star + 1;
            st += 1;
            t = st;
        } else {
            return false;
        }
    }
    pat[p..].iter().all(|&c| c == '*')
}

fn to_filetime(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
        .saturating_add(11_644_473_600)
        .saturating_mul(10_000_000)
}

fn timestamps(m: &Metadata) -> (u64, u64, u64) {
    let w = m.modified().map_or(0, to_filetime);
    (
        m.created().map_or(w, to_filetime),
        m.accessed().map_or(w, to_filetime),
        w,
    )
}

fn file_attrs(m: &Metadata, ro: bool) -> u32 {
    let base = if m.is_dir() { 0x10 } else { 0x80 };
    if ro || m.permissions().readonly() {
        base | 0x01
    } else {
        base
    }
}

fn encode_file_basic_info(m: &Metadata, ro: bool) -> Vec<u8> {
    let (c, a, w) = timestamps(m);
    let mut b = Vec::with_capacity(36);
    put_u64s(&mut b, &[c, a, w, w]);
    put_u32(&mut b, file_attrs(m, ro));
    b
}

fn encode_file_standard_info(m: &Metadata) -> Vec<u8> {
    let sz = m.len();
    let mut b = Vec::with_capacity(22);
    put_u64s(&mut b, &[sz.saturating_add(4095) & !4095u64, sz]);
    put_u32(&mut b, 1);
    b.extend_from_slice(&[0, u8::from(m.is_dir())]);
    b
}

pub(super) fn encode_dir_entry(class: u32, name: &str, m: &Metadata, ro: bool) -> Option<Vec<u8>> {
    let u = utf16_raw(name);
    let ulen = u32::try_from(u.len()).unwrap_or(0);
    let mut b = Vec::with_capacity(96 + u.len());
    put_u32s(&mut b, &[0, 0]);
    if class == FILE_NAMES_INFORMATION {
        put_u32(&mut b, ulen);
        b.extend_from_slice(&u);
        return Some(b);
    }
    if !matches!(
        class,
        FILE_DIRECTORY_INFORMATION
            | FILE_FULL_DIRECTORY_INFORMATION
            | FILE_BOTH_DIRECTORY_INFORMATION
    ) {
        return None;
    }
    let (c, a, w) = timestamps(m);
    let sz = m.len();
    put_u64s(
        &mut b,
        &[c, a, w, w, sz, sz.saturating_add(4095) & !4095u64],
    );
    put_u32s(&mut b, &[file_attrs(m, ro), ulen]);
    if class != FILE_DIRECTORY_INFORMATION {
        put_u32(&mut b, 0);
    }
    if class == FILE_BOTH_DIRECTORY_INFORMATION {
        b.push(0); // offset 68: ShortNameLength
        b.push(0); // offset 69: Reserved (MS-FSCC §2.4.8)
        b.extend_from_slice(&[0u8; 24]); // offsets 70..94: ShortName
    }
    b.extend_from_slice(&u);
    Some(b)
}
