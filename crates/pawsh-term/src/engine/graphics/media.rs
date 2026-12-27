//! Sandboxed Kitty Graphics transmission media loaders:
//! - `t=d`: direct base64 payload (already decoded and bounded)
//! - `t=f`: regular file read with strict symlink/traversal/device/OS-dir/size-cap checks
//! - `t=t`: temporary file read + unlink ONLY when canonicalized inside a system temp dir
//!   AND path contains `"tty-graphics-protocol"` (per Kitty Graphics spec)
//! - `t=s`: POSIX shared memory (`shm_open` + `fstat` cap + bounded read + `shm_unlink`)

use std::fs;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Component, Path, PathBuf};

use super::GraphicsError;

/// Required substring in `t=t` temp file paths before reading or unlinking per the Kitty spec.
pub const KITTY_TEMP_PATH_MARKER: &str = "tty-graphics-protocol";

/// Resolves the raw Kitty image payload bytes for transmission medium `t=d | f | t | s`,
/// honoring optional `S=` (`read_size`) and `O=` (`offset`) parameters while strictly
/// enforcing `max_bytes` BEFORE allocating or reading.
pub fn load_kitty_medium_payload(
    medium: u8,
    decoded_payload: Vec<u8>,
    read_size: usize,
    offset: usize,
    max_bytes: usize,
) -> Result<Vec<u8>, GraphicsError> {
    match medium {
        b'd' => Ok(decoded_payload),
        b'f' => read_sandboxed_file(&decoded_payload, read_size, offset, max_bytes, false),
        b't' => read_sandboxed_file(&decoded_payload, read_size, offset, max_bytes, true),
        b's' => read_posix_shm(&decoded_payload, read_size, offset, max_bytes),
        _ => Err(GraphicsError::UnsupportedMedium),
    }
}

/// Returns canonicalized system temporary directories permitted for `t=t` temp files.
fn allowed_temp_roots() -> Vec<PathBuf> {
    let mut roots = Vec::with_capacity(2);
    if let Ok(canon) = fs::canonicalize(std::env::temp_dir()) {
        roots.push(canon);
    }
    #[cfg(unix)]
    {
        if let Ok(canon_tmp) = fs::canonicalize(Path::new("/tmp"))
            && !roots.iter().any(|r| r == &canon_tmp)
        {
            roots.push(canon_tmp);
        }
    }
    roots
}

/// Returns `true` iff `canonical` is strictly inside an allowed system temporary directory
/// AND its UTF-8 representation contains [`KITTY_TEMP_PATH_MARKER`].
pub(crate) fn is_safe_kitty_temp_path(canonical: &Path) -> bool {
    let Some(as_str) = canonical.to_str() else {
        return false;
    };
    if !as_str.contains(KITTY_TEMP_PATH_MARKER) {
        return false;
    }
    let roots = allowed_temp_roots();
    roots
        .iter()
        .any(|root| canonical != root.as_path() && canonical.starts_with(root))
}

/// Rejects sensitive Unix system trees (`/etc`, `/proc`, `/sys`, `/dev`) that should never
/// be read as terminal graphics payloads.
fn is_forbidden_system_path(canonical: &Path) -> bool {
    #[cfg(unix)]
    {
        const FORBIDDEN: &[&str] = &["/etc", "/private/etc", "/proc", "/sys", "/dev"];
        FORBIDDEN.iter().any(|prefix| canonical.starts_with(prefix))
    }
    #[cfg(not(unix))]
    {
        let _ = canonical;
        false
    }
}

fn parse_utf8_path(raw: &[u8]) -> Result<&str, GraphicsError> {
    // Some senders include a single trailing NUL terminator in base64-encoded filenames.
    let trimmed = raw.strip_suffix(&[0]).unwrap_or(raw);
    if trimmed.is_empty() || trimmed.contains(&0) {
        return Err(GraphicsError::InvalidParameters(
            "empty or NUL-containing graphics path",
        ));
    }
    std::str::from_utf8(trimmed)
        .map_err(|_| GraphicsError::InvalidParameters("non-UTF8 graphics path"))
}

fn read_sandboxed_file(
    raw_path: &[u8],
    read_size: usize,
    offset: usize,
    max_bytes: usize,
    is_temp: bool,
) -> Result<Vec<u8>, GraphicsError> {
    let path_str = parse_utf8_path(raw_path)?;
    let path = Path::new(path_str);

    // Reject parent-directory traversal (`..`) outright before touching the filesystem.
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(GraphicsError::InvalidParameters(
            "path traversal component rejected",
        ));
    }

    // Reject leaf symlinks and non-regular files (devices, FIFOs, sockets, directories).
    let link_meta = fs::symlink_metadata(path)
        .map_err(|_| GraphicsError::InvalidParameters("graphics file unreadable"))?;
    if link_meta.file_type().is_symlink() {
        return Err(GraphicsError::InvalidParameters(
            "symlink graphics file rejected",
        ));
    }
    if !link_meta.file_type().is_file() {
        return Err(GraphicsError::InvalidParameters(
            "non-regular graphics file rejected",
        ));
    }

    // Canonicalize to resolve any intermediate directory symlinks (e.g. `/var` -> `/private/var`,
    // or a symlinked directory pointing outside temp dir into `/etc`).
    let canonical = fs::canonicalize(path)
        .map_err(|_| GraphicsError::InvalidParameters("cannot canonicalize graphics file"))?;

    if is_forbidden_system_path(&canonical) {
        return Err(GraphicsError::InvalidParameters(
            "forbidden system path rejected",
        ));
    }

    if is_temp && !is_safe_kitty_temp_path(&canonical) {
        // Critically: NEVER unlink a path outside the temp dir or without `tty-graphics-protocol`.
        return Err(GraphicsError::InvalidParameters(
            "t=t file must reside in system temp dir and contain tty-graphics-protocol",
        ));
    }

    let bytes = read_open_file_bounded(&canonical, read_size, offset, max_bytes)?;

    if is_temp && is_safe_kitty_temp_path(&canonical) {
        // File handle is dropped above before unlinking.
        let _ = fs::remove_file(&canonical);
    }

    Ok(bytes)
}

fn read_open_file_bounded(
    canonical: &Path,
    read_size: usize,
    offset: usize,
    max_bytes: usize,
) -> Result<Vec<u8>, GraphicsError> {
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(canonical)
            .map_err(|_| GraphicsError::InvalidParameters("failed to open graphics file"))?
    };
    #[cfg(not(unix))]
    let mut file = fs::File::open(canonical)
        .map_err(|_| GraphicsError::InvalidParameters("failed to open graphics file"))?;
    let meta = file
        .metadata()
        .map_err(|_| GraphicsError::InvalidParameters("failed to stat graphics file"))?;
    if !meta.file_type().is_file() {
        return Err(GraphicsError::InvalidParameters(
            "opened graphics descriptor is not a regular file",
        ));
    }

    let file_len = meta.len();
    let offset_u64 = u64::try_from(offset).map_err(|_| GraphicsError::PayloadTooLarge)?;
    if offset_u64 > file_len {
        return Err(GraphicsError::InvalidParameters(
            "graphics file offset exceeds length",
        ));
    }
    let avail = file_len - offset_u64;
    let want_u64 = if read_size > 0 {
        let req = u64::try_from(read_size).map_err(|_| GraphicsError::PayloadTooLarge)?;
        req.min(avail)
    } else {
        avail
    };
    let max_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if want_u64 > max_u64 {
        return Err(GraphicsError::PayloadTooLarge);
    }

    if offset_u64 > 0 {
        file.seek(SeekFrom::Start(offset_u64))
            .map_err(|_| GraphicsError::InvalidParameters("failed to seek graphics file"))?;
    }

    let want_usize = usize::try_from(want_u64).map_err(|_| GraphicsError::PayloadTooLarge)?;
    let mut out = Vec::with_capacity(want_usize);
    let take_limit = if read_size > 0 {
        want_u64
    } else {
        max_u64.saturating_add(1)
    };
    let mut limited = file.take(take_limit);
    limited
        .read_to_end(&mut out)
        .map_err(|_| GraphicsError::InvalidParameters("failed to read graphics file"))?;
    if out.len() > max_bytes {
        return Err(GraphicsError::PayloadTooLarge);
    }
    Ok(out)
}

#[cfg(unix)]
struct ShmUnlinkGuard(std::ffi::CString);

#[cfg(unix)]
impl Drop for ShmUnlinkGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid NUL-terminated C string matching the opened shm object.
        let _ = unsafe { libc::shm_unlink(self.0.as_ptr()) };
    }
}

#[cfg(unix)]
struct MmapGuard {
    ptr: *mut libc::c_void,
    len: usize,
}

#[cfg(unix)]
impl Drop for MmapGuard {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` was returned by `mmap` with length `self.len`.
        let _ = unsafe { libc::munmap(self.ptr, self.len) };
    }
}

#[cfg(unix)]
fn read_posix_shm(
    raw_name: &[u8],
    read_size: usize,
    offset: usize,
    max_bytes: usize,
) -> Result<Vec<u8>, GraphicsError> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

    let name_str = parse_utf8_path(raw_name)?;
    if name_str.len() > 255 || name_str.contains("..") {
        return Err(GraphicsError::InvalidParameters("invalid shm object name"));
    }
    let normalized = if name_str.starts_with('/') {
        name_str.to_owned()
    } else {
        format!("/{name_str}")
    };
    // Reject extra path separators inside POSIX shm name (portable POSIX requires `/name`).
    if normalized[1..].contains('/') {
        return Err(GraphicsError::InvalidParameters(
            "shm name must not contain nested path separators",
        ));
    }
    let c_name = CString::new(normalized)
        .map_err(|_| GraphicsError::InvalidParameters("NUL in shm object name"))?;

    // SAFETY: `c_name` is a valid NUL-terminated C string; `shm_open` with `O_RDONLY`
    // takes no mode variadic argument on Linux/macOS/BSD and returns `-1` on error.
    let raw_fd = unsafe { libc::shm_open(c_name.as_ptr(), libc::O_RDONLY, 0) };
    if raw_fd < 0 {
        return Err(GraphicsError::InvalidParameters(
            "failed to open POSIX shared memory object",
        ));
    }
    // SAFETY: `raw_fd >= 0` is a freshly opened owned file descriptor from `shm_open`.
    let owned_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };

    // Always unlink the shm name when exiting this scope (per Kitty spec) so `/dev/shm` never leaks.
    let _unlink_guard = ShmUnlinkGuard(c_name);

    // Inspect shared memory object size BEFORE allocating or reading.
    // SAFETY: `libc::stat` is a plain C struct safe to zero-initialize; `fstat` writes into it.
    let mut stat_buf: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `owned_fd` is open and `stat_buf` points to valid writable storage.
    if unsafe { libc::fstat(owned_fd.as_raw_fd(), &raw mut stat_buf) } != 0 {
        return Err(GraphicsError::InvalidParameters(
            "failed to stat POSIX shared memory object",
        ));
    }
    if stat_buf.st_size < 0 {
        return Err(GraphicsError::InvalidParameters("negative shm size"));
    }
    let shm_len = u64::try_from(stat_buf.st_size).map_err(|_| GraphicsError::PayloadTooLarge)?;
    let max_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    // Reject oversized shared memory objects BEFORE mapping (allowing 64 KiB headroom for OS
    // page-size rounding such as Apple Silicon 16 KiB pages).
    let max_shm_len = max_u64.saturating_add(64 * 1024);
    if shm_len > max_shm_len {
        return Err(GraphicsError::PayloadTooLarge);
    }
    let offset_u64 = u64::try_from(offset).map_err(|_| GraphicsError::PayloadTooLarge)?;
    if offset_u64 > shm_len {
        return Err(GraphicsError::InvalidParameters(
            "shm offset exceeds length",
        ));
    }
    let avail = shm_len - offset_u64;
    let want_u64 = if read_size > 0 {
        let req = u64::try_from(read_size).map_err(|_| GraphicsError::PayloadTooLarge)?;
        req.min(avail)
    } else {
        avail
    };
    if want_u64 > max_u64 {
        return Err(GraphicsError::PayloadTooLarge);
    }

    let want_usize = usize::try_from(want_u64).map_err(|_| GraphicsError::PayloadTooLarge)?;
    if want_usize == 0 {
        return Ok(Vec::new());
    }

    // Map ONLY the minimal page-aligned sub-window covering `[offset, offset + want_usize)` so
    // an arbitrary `O=` offset can never force an unbounded mapping.
    // SAFETY: `sysconf(_SC_PAGESIZE)` is a read-only POSIX query with no preconditions.
    let raw_page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let page_size = usize::try_from(raw_page)
        .ok()
        .filter(|&p| p >= 4096 && p.is_power_of_two())
        .unwrap_or(4096);
    let aligned_offset = offset & !(page_size - 1);
    let sub_offset = offset - aligned_offset;
    let window_len = sub_offset
        .checked_add(want_usize)
        .ok_or(GraphicsError::PayloadTooLarge)?;
    if window_len > max_bytes.saturating_add(page_size) {
        return Err(GraphicsError::PayloadTooLarge);
    }
    let aligned_off_t =
        libc::off_t::try_from(aligned_offset).map_err(|_| GraphicsError::PayloadTooLarge)?;

    // Use POSIX `mmap(PROT_READ, MAP_SHARED)` because macOS/Darwin XNU does not support
    // `read(2)`/`lseek(2)` on `shm_open` descriptors (only `ftruncate` + `mmap`).
    // SAFETY: `owned_fd` is a valid open `shm_open` descriptor and
    // `aligned_offset + window_len == offset + want_usize <= shm_len`.
    let mapped = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            window_len,
            libc::PROT_READ,
            libc::MAP_SHARED,
            owned_fd.as_raw_fd(),
            aligned_off_t,
        )
    };
    if mapped == libc::MAP_FAILED {
        return Err(GraphicsError::InvalidParameters(
            "failed to mmap POSIX shared memory object",
        ));
    }

    let _mmap_guard = MmapGuard {
        ptr: mapped,
        len: window_len,
    };

    // SAFETY: `mapped` is valid for `window_len` readable bytes and `sub_offset + want_usize == window_len`.
    let full_slice = unsafe { std::slice::from_raw_parts(mapped.cast::<u8>(), window_len) };
    let end = sub_offset
        .checked_add(want_usize)
        .ok_or(GraphicsError::PayloadTooLarge)?;
    if end > full_slice.len() {
        return Err(GraphicsError::PayloadTooLarge);
    }
    Ok(full_slice[sub_offset..end].to_vec())
}

#[cfg(not(unix))]
fn read_posix_shm(
    _raw_name: &[u8],
    _read_size: usize,
    _offset: usize,
    _max_bytes: usize,
) -> Result<Vec<u8>, GraphicsError> {
    Err(GraphicsError::UnsupportedMedium)
}
