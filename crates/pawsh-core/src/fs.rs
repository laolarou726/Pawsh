//! Crash-safe atomic file writes and cross-platform tilde (`~`) path expansion.
//!
//! Centralizes filesystem primitives previously duplicated across `pawsh-config`, `pawsh-ssh`,
//! and plugins, replacing Windows's non-atomic `remove_file + rename` fallback with Win32
//! `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Atomically writes `bytes` to `target` using a sibling temporary file, `sync_all`, and an
/// atomic replace-in-place rename.
///
/// Creates missing parent directories if needed. On Windows, uses Win32 `MoveFileExW` with
/// `MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH` so `target` is never deleted prior to
/// replacement.
pub fn atomic_write(target: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic_write_with_mode(target, bytes, None)
}

/// Variant of [`atomic_write`] that applies an optional Unix file permission mode (e.g. `0o600`
/// for SSH `known_hosts` and `~/.ssh/config`) to the temporary file before writing data.
///
/// On non-Unix targets `unix_mode` is ignored.
pub fn atomic_write_with_mode(
    target: &Path,
    bytes: &[u8],
    unix_mode: Option<u32>,
) -> io::Result<()> {
    #[cfg(not(unix))]
    let _ = unix_mode;

    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.exists() {
        fs::create_dir_all(parent)?;
    }

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("pawsh");
    let pid = std::process::id();
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{pid}.{seq}"));

    let write_result = (|| -> io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        if let Some(mode) = unix_mode {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = replace_file_atomically(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

#[cfg(windows)]
fn replace_file_atomically(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::thread;
    use std::time::Duration;

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x0000_0001;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const MAX_ATTEMPTS: usize = 4;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
    }

    let src: Vec<u16> = from
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst: Vec<u16> = to
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    for attempt in 0..MAX_ATTEMPTS {
        // SAFETY: `src` and `dst` are valid NUL-terminated UTF-16 buffers that outlive the FFI call.
        let ok = unsafe {
            MoveFileExW(
                src.as_ptr(),
                dst.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok != 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        let transient = matches!(
            err.raw_os_error(),
            Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
        );
        if transient && attempt + 1 < MAX_ATTEMPTS {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        return Err(err);
    }
    Err(io::Error::last_os_error())
}

#[cfg(not(windows))]
fn replace_file_atomically(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

/// Resolves the current user's home directory from standard OS environment variables
/// (`USERPROFILE` / `HOMEDRIVE`+`HOMEPATH` / `HOME` on Windows, `HOME` on Unix).
pub fn env_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(profile));
        }
        if let (Some(drive), Some(path)) = (
            std::env::var_os("HOMEDRIVE").filter(|v| !v.is_empty()),
            std::env::var_os("HOMEPATH").filter(|v| !v.is_empty()),
        ) {
            let mut combined = drive;
            combined.push(path);
            return Some(PathBuf::from(combined));
        }
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
}

/// Expands a leading `~`, `~/...`, or `~\...` path segment against `home_dir`.
///
/// Leaves paths that do not start with `~`, or when `home_dir` is `None`, untouched.
pub fn expand_tilde_with_home(path: impl AsRef<Path>, home_dir: Option<&Path>) -> PathBuf {
    let path = path.as_ref();
    let Some(home) = home_dir else {
        return path.to_path_buf();
    };
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    if raw == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        let trimmed = rest.trim_start_matches(['/', '\\']);
        return if trimmed.is_empty() {
            home.to_path_buf()
        } else {
            home.join(trimmed)
        };
    }
    path.to_path_buf()
}

/// Expands a leading `~`, `~/...`, or `~\...` path segment using [`env_home_dir`].
pub fn expand_tilde(path: impl AsRef<Path>) -> PathBuf {
    let home = env_home_dir();
    expand_tilde_with_home(path, home.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn atomic_write_creates_replaces_and_leaves_no_temp_files() {
        let dir = TempDir::new().expect("temp dir");
        let target = dir.path().join("nested").join("config.toml");

        atomic_write(&target, b"version = 1\n").expect("initial atomic write");
        assert_eq!(
            fs::read_to_string(&target).expect("read v1"),
            "version = 1\n"
        );

        atomic_write_with_mode(&target, b"version = 2\n", Some(0o600))
            .expect("replacement atomic write");
        assert_eq!(
            fs::read_to_string(&target).expect("read v2"),
            "version = 2\n"
        );

        let entries: Vec<_> = fs::read_dir(target.parent().expect("parent"))
            .expect("read_dir")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["config.toml".to_string()]);
    }

    #[test]
    fn expand_tilde_handles_bare_slash_backslash_and_non_tilde() {
        let home = Path::new("/home/alice");
        assert_eq!(
            expand_tilde_with_home("~", Some(home)),
            PathBuf::from("/home/alice")
        );
        assert_eq!(
            expand_tilde_with_home("~/", Some(home)),
            PathBuf::from("/home/alice")
        );
        assert_eq!(
            expand_tilde_with_home("~\\", Some(home)),
            PathBuf::from("/home/alice")
        );
        assert_eq!(
            expand_tilde_with_home("~/.ssh/config", Some(home)),
            home.join(".ssh/config")
        );
        assert_eq!(
            expand_tilde_with_home("~\\logs\\pawsh", Some(home)),
            home.join("logs\\pawsh")
        );
        // Multiple slashes must not escape `home` via `Path::join("/etc")`.
        assert_eq!(
            expand_tilde_with_home("~//etc/passwd", Some(home)),
            home.join("etc/passwd")
        );
        assert_eq!(
            expand_tilde_with_home("~bob/file", Some(home)),
            PathBuf::from("~bob/file")
        );
        assert_eq!(
            expand_tilde_with_home("/abs/path", Some(home)),
            PathBuf::from("/abs/path")
        );
        assert_eq!(
            expand_tilde_with_home("~/file", None),
            PathBuf::from("~/file")
        );
    }
}
