//! Cross-platform local filesystem path normalization and Windows logical drive navigation
//! helpers for `pawsh.sftp`.
//!
//! Pure functions take an explicit `is_windows: bool` flag so every Windows drive-letter,
//! UNC share, trailing-slash, and parent-of-drive-root edge case is deterministically unit-tested
//! across Windows, macOS, and Linux.

use crate::state::LocalEntry;
use std::path::{Path, PathBuf};

/// Navigation target computed when stepping one directory level up (`↑`) in the local pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalParentTarget {
    /// Navigate to this parent directory.
    Directory(PathBuf),
    /// Navigate above a Windows drive or UNC share root to the virtual "This PC (Drives)" view.
    DrivesRoot,
    /// Already at the topmost navigable local root (`/` on Unix or Drives root on Windows).
    None,
}

/// Decodes a Win32 `GetLogicalDrives()` 26-bit mask into ordered drive root paths
/// (`A:\`, `C:\`, `D:\`, ...).
#[must_use]
pub fn windows_drives_from_bitmask(mask: u32) -> Vec<PathBuf> {
    let mut drives = Vec::new();
    for bit in 0u8..26u8 {
        if (mask & (1u32 << bit)) != 0 {
            let letter = char::from(b'A' + bit);
            drives.push(PathBuf::from(format!("{letter}:\\")));
        }
    }
    drives
}

/// Enumerates currently available Windows logical drives via `kernel32!GetLogicalDrives`.
///
/// Uses the kernel's logical-drive bitmask rather than probing `A:\`..`Z:\` on disk so
/// disconnected network shares and empty optical drives never stall the async worker.
#[cfg(windows)]
#[must_use]
pub fn enumerate_windows_drives() -> Vec<PathBuf> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalDrives() -> u32;
    }
    // SAFETY: `GetLogicalDrives` takes no arguments and returns a bitmask of currently available
    // logical drives (or `0` on failure).
    let mask = unsafe { GetLogicalDrives() };
    windows_drives_from_bitmask(mask)
}

/// Returns an empty list on non-Windows platforms, which use a single `/` filesystem root.
#[cfg(not(windows))]
#[must_use]
pub fn enumerate_windows_drives() -> Vec<PathBuf> {
    Vec::new()
}

/// Converts enumerated Windows drive roots into [`LocalEntry`] rows for the virtual Drives view.
#[must_use]
pub fn drives_to_local_entries(drives: &[PathBuf]) -> Vec<LocalEntry> {
    drives
        .iter()
        .map(|drive| LocalEntry {
            name: drive.display().to_string(),
            path: drive.clone(),
            is_dir: true,
            size: 0,
            modified_secs: None,
        })
        .collect()
}

/// Extracts the canonical uppercase Windows drive letter (`'A'..='Z'`) from a path string
/// (`C:\...`, `d:/...`, `e:`, or verbatim `\\?\D:\...`).
#[must_use]
pub fn windows_drive_letter_str(raw: &str) -> Option<char> {
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(char::from(bytes[0]).to_ascii_uppercase())
    } else {
        None
    }
}

/// Returns `true` when `raw` names a Windows drive root (`C:`, `C:\`, `d:/`, `\\?\D:\`).
#[must_use]
pub fn is_windows_drive_root_str(raw: &str) -> bool {
    let trimmed = raw.trim();
    let stripped = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    let bytes = stripped.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return false;
    }
    stripped[2..].bytes().all(|b| b == b'\\' || b == b'/')
}

/// Formats a compact chip label (`"C:"`, `"D:"`) for a Windows drive root path.
#[must_use]
pub fn drive_chip_label(drive: &Path) -> String {
    let text = drive.to_string_lossy();
    match windows_drive_letter_str(&text) {
        Some(letter) => format!("{letter}:"),
        None => text.into_owned(),
    }
}

/// Returns `true` when `path` resides on the same Windows drive letter as `drive`
/// (case-insensitive).
#[must_use]
pub fn path_matches_drive(path: &Path, drive: &Path) -> bool {
    let path_letter = windows_drive_letter_str(&path.to_string_lossy());
    let drive_letter = windows_drive_letter_str(&drive.to_string_lossy());
    matches!((path_letter, drive_letter), (Some(a), Some(b)) if a == b)
}

/// Normalizes user-entered local path text (`LocalPath`, `UploadLocalPath`, `StageLocalFolder`)
/// for the current platform.
///
/// Strips optional surrounding quotes (e.g. from Windows Explorer "Copy as path"), expands `~`,
/// canonicalizes Windows drive letters (`d:` / `D:/` -> `D:\`, `e:/data/` -> `E:\data`), and
/// resolves relative segments cleanly against `current_dir`.
#[must_use]
pub fn normalize_local_path(raw: &str, current_dir: Option<&Path>) -> Option<PathBuf> {
    let home = dirs::home_dir();
    normalize_local_path_input(raw, home.as_deref(), current_dir, cfg!(windows))
}

/// Normalizes an existing [`PathBuf`] (e.g. from config or programmatic navigation) for the
/// current platform without altering non-UTF-8 paths.
#[must_use]
pub fn normalize_local_path_buf(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed == "." {
        return path;
    }
    let home = dirs::home_dir();
    normalize_local_path_input(trimmed, home.as_deref(), None, cfg!(windows)).unwrap_or(path)
}

/// Pure, platform-parameterized local path normalizer.
#[must_use]
pub fn normalize_local_path_input(
    raw: &str,
    home_dir: Option<&Path>,
    current_dir: Option<&Path>,
    is_windows: bool,
) -> Option<PathBuf> {
    let cleaned = strip_matching_quotes(raw.trim()).trim();
    if cleaned.is_empty() {
        return None;
    }

    // 1. Expand leading `~`, `~/...`, `~\...`.
    if cleaned == "~" {
        let base = home_dir.map_or_else(|| PathBuf::from("~"), Path::to_path_buf);
        return Some(if is_windows {
            normalize_windows_str(&base.to_string_lossy(), None)
        } else {
            normalize_unix_str(&base.to_string_lossy())
        });
    }
    if let Some(rest) = cleaned
        .strip_prefix("~/")
        .or_else(|| cleaned.strip_prefix("~\\"))
    {
        if let Some(home) = home_dir {
            let joined = join_str_segments(&home.to_string_lossy(), rest, is_windows);
            return Some(if is_windows {
                normalize_windows_str(&joined, None)
            } else {
                normalize_unix_str(&joined)
            });
        }
        return Some(PathBuf::from(cleaned));
    }

    if is_windows {
        Some(normalize_windows_str(cleaned, current_dir))
    } else {
        Some(normalize_unix_with_base(cleaned, current_dir))
    }
}

/// Resolves one-level-up (`↑`) navigation for the current platform.
#[must_use]
pub fn resolve_local_parent(current: &Path, showing_drives: bool) -> LocalParentTarget {
    resolve_local_parent_for_platform(current, showing_drives, cfg!(windows))
}

/// Returns `true` when the local Up (`↑`) button should be enabled.
#[must_use]
pub fn can_navigate_local_up(current: &Path, showing_drives: bool) -> bool {
    resolve_local_parent(current, showing_drives) != LocalParentTarget::None
}

/// Pure, platform-parameterized parent resolver.
///
/// On Windows:
/// - `D:\projects\app` -> `Directory(D:\projects)`
/// - `D:\projects` -> `Directory(D:\)`
/// - `D:\` (or `C:\`) -> `DrivesRoot`
/// - `\\server\share\docs` -> `Directory(\\server\share)`
/// - `\\server\share` -> `DrivesRoot`
/// - `showing_drives == true` -> `None`
///
/// On Unix/macOS:
/// - `/Users/dev/project` -> `Directory(/Users/dev)`
/// - `/Users` -> `Directory(/)`
/// - `/` -> `None`
#[must_use]
pub fn resolve_local_parent_for_platform(
    current: &Path,
    showing_drives: bool,
    is_windows: bool,
) -> LocalParentTarget {
    if showing_drives {
        return LocalParentTarget::None;
    }

    let raw = current.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return if is_windows {
            LocalParentTarget::DrivesRoot
        } else {
            LocalParentTarget::None
        };
    }

    if is_windows {
        let (verbatim, body) = match trimmed.strip_prefix(r"\\?\") {
            Some(rest) => (true, rest),
            None => (false, trimmed),
        };

        // Verbatim UNC (`\\?\UNC\server\share\...`)
        if verbatim && let Some(unc_body) = strip_ascii_prefix_ignore_case(body, r"UNC\") {
            let parts = split_clean_segments(unc_body);
            if parts.len() <= 2 {
                return LocalParentTarget::DrivesRoot;
            }
            let parent_parts = &parts[..parts.len() - 1];
            return LocalParentTarget::Directory(PathBuf::from(format!(
                r"\\?\UNC\{}",
                parent_parts.join("\\")
            )));
        }

        // Standard Windows drive path (`C:\...`, `d:/...`, `D:`)
        if let Some(letter) = windows_drive_letter_str(body) {
            let parts = split_clean_segments(&body[2..]);
            if parts.is_empty() {
                return LocalParentTarget::DrivesRoot;
            }
            let prefix = if verbatim { r"\\?\" } else { "" };
            if parts.len() == 1 {
                return LocalParentTarget::Directory(PathBuf::from(format!("{prefix}{letter}:\\")));
            }
            let parent_parts = &parts[..parts.len() - 1];
            return LocalParentTarget::Directory(PathBuf::from(format!(
                "{prefix}{letter}:\\{}",
                parent_parts.join("\\")
            )));
        }

        // Standard UNC share (`\\server\share\...` or `//server/share/...`)
        if is_unc_prefix(body) {
            let parts = split_clean_segments(&body[2..]);
            if parts.len() <= 2 {
                return LocalParentTarget::DrivesRoot;
            }
            let parent_parts = &parts[..parts.len() - 1];
            return LocalParentTarget::Directory(PathBuf::from(format!(
                r"\\{}",
                parent_parts.join("\\")
            )));
        }

        // Fallback for non-drive paths on Windows
        match current.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(parent) => LocalParentTarget::Directory(parent.to_path_buf()),
            None => LocalParentTarget::DrivesRoot,
        }
    } else {
        if trimmed == "/" {
            return LocalParentTarget::None;
        }
        let no_trail = trimmed.trim_end_matches('/');
        if no_trail.is_empty() {
            return LocalParentTarget::None;
        }
        match no_trail.rfind('/') {
            Some(0) => LocalParentTarget::Directory(PathBuf::from("/")),
            Some(idx) => LocalParentTarget::Directory(PathBuf::from(&no_trail[..idx])),
            None => LocalParentTarget::None,
        }
    }
}

fn strip_matching_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn strip_ascii_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

fn is_unc_prefix(s: &str) -> bool {
    s.starts_with(r"\\") || s.starts_with("//")
}

fn split_clean_segments(raw: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split(['\\', '/']) {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts
}

fn join_str_segments(base: &str, rel: &str, is_windows: bool) -> String {
    let sep = if is_windows { '\\' } else { '/' };
    let mut out = base.to_string();
    if !out.ends_with(['/', '\\']) {
        out.push(sep);
    }
    out.push_str(rel);
    out
}

fn normalize_windows_str(raw: &str, current_dir: Option<&Path>) -> PathBuf {
    let (verbatim, body) = match raw.strip_prefix(r"\\?\") {
        Some(rest) => (true, rest),
        None => (false, raw),
    };

    // Verbatim UNC (`\\?\UNC\server\share\...`)
    if verbatim && let Some(unc_body) = strip_ascii_prefix_ignore_case(body, r"UNC\") {
        return PathBuf::from(format_unc_path(r"\\?\UNC\", unc_body));
    }

    // Drive-prefixed path (`D:`, `d:\projects`, `E:/data/`, `d:sub`, `\\?\D:\...`)
    if let Some(letter) = windows_drive_letter_str(body) {
        let parts = split_clean_segments(&body[2..]);
        let prefix = if verbatim { r"\\?\" } else { "" };
        return if parts.is_empty() {
            PathBuf::from(format!("{prefix}{letter}:\\"))
        } else {
            PathBuf::from(format!("{prefix}{letter}:\\{}", parts.join("\\")))
        };
    }

    // Standard UNC path (`\\server\share\...` or `//server/share/...`)
    if is_unc_prefix(body) {
        return PathBuf::from(format_unc_path(r"\\", &body[2..]));
    }

    // Single leading slash (`\` or `/projects`): resolve onto current drive when known.
    if body.starts_with(['\\', '/']) {
        let parts = split_clean_segments(body);
        if let Some(letter) =
            current_dir.and_then(|cur| windows_drive_letter_str(&cur.to_string_lossy()))
        {
            return if parts.is_empty() {
                PathBuf::from(format!("{letter}:\\"))
            } else {
                PathBuf::from(format!("{letter}:\\{}", parts.join("\\")))
            };
        }
        return if parts.is_empty() {
            PathBuf::from("\\")
        } else {
            PathBuf::from(format!("\\{}", parts.join("\\")))
        };
    }

    // Relative path: resolve against `current_dir` when available.
    if let Some(cur) = current_dir {
        let cur_str = cur.to_string_lossy();
        if !cur_str.is_empty() {
            let combined = join_str_segments(&cur_str, body, true);
            return normalize_windows_str(&combined, None);
        }
    }

    PathBuf::from(raw)
}

fn format_unc_path(prefix: &str, body: &str) -> String {
    let mut raw_iter = body.split(['\\', '/']).filter(|seg| !seg.is_empty());
    let Some(server) = raw_iter.next() else {
        return prefix.to_string();
    };
    let Some(share) = raw_iter.next() else {
        return format!("{prefix}{server}");
    };
    let mut tail: Vec<&str> = Vec::new();
    for seg in raw_iter {
        match seg {
            "." => {}
            ".." => {
                tail.pop();
            }
            other => tail.push(other),
        }
    }
    if tail.is_empty() {
        format!("{prefix}{server}\\{share}")
    } else {
        format!("{prefix}{server}\\{share}\\{}", tail.join("\\"))
    }
}

fn normalize_unix_with_base(raw: &str, current_dir: Option<&Path>) -> PathBuf {
    if raw.starts_with('/') {
        return normalize_unix_str(raw);
    }
    if let Some(cur) = current_dir {
        let cur_str = cur.to_string_lossy();
        if !cur_str.is_empty() {
            let combined = join_str_segments(&cur_str, raw, false);
            return if combined.starts_with('/') {
                normalize_unix_str(&combined)
            } else {
                PathBuf::from(combined)
            };
        }
    }
    PathBuf::from(raw)
}

fn normalize_unix_str(raw: &str) -> PathBuf {
    if !raw.starts_with('/') {
        return PathBuf::from(raw);
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        PathBuf::from("/")
    } else {
        PathBuf::from(format!("/{}", parts.join("/")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_drive_bitmask_decodes_ordered_drive_roots() {
        assert_eq!(windows_drives_from_bitmask(0), Vec::<PathBuf>::new());

        // C (bit 2), D (bit 3), E (bit 4), Z (bit 25)
        let mask = (1u32 << 2) | (1u32 << 3) | (1u32 << 4) | (1u32 << 25);
        assert_eq!(
            windows_drives_from_bitmask(mask),
            vec![
                PathBuf::from(r"C:\"),
                PathBuf::from(r"D:\"),
                PathBuf::from(r"E:\"),
                PathBuf::from(r"Z:\"),
            ]
        );

        let entries = drives_to_local_entries(&windows_drives_from_bitmask(mask));
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[1].name, r"D:\");
        assert_eq!(entries[1].path, PathBuf::from(r"D:\"));
        assert!(entries[1].is_dir);
    }

    #[test]
    fn drive_chip_labels_and_matching_are_case_insensitive() {
        assert_eq!(drive_chip_label(Path::new(r"C:\")), "C:");
        assert_eq!(drive_chip_label(Path::new(r"d:\")), "D:");
        assert!(path_matches_drive(
            Path::new(r"d:\projects\pawsh"),
            Path::new(r"D:\")
        ));
        assert!(path_matches_drive(
            Path::new(r"E:/data/logs"),
            Path::new(r"e:\")
        ));
        assert!(!path_matches_drive(
            Path::new(r"C:\Users\orangel"),
            Path::new(r"D:\")
        ));
        assert!(!path_matches_drive(
            Path::new(r"\\nas\share"),
            Path::new(r"C:\")
        ));
    }

    #[test]
    fn normalize_windows_drive_paths_handles_bare_drives_slashes_quotes_and_unc() {
        let home = Path::new(r"C:\Users\orangel");
        let cur_c = Path::new(r"C:\Users\orangel");
        let cur_d = Path::new(r"D:\projects\pawsh");

        // Bare drive letters and drive roots (case-insensitive, forward/back slashes)
        assert_eq!(
            normalize_local_path_input("D:", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"D:\"))
        );
        assert_eq!(
            normalize_local_path_input("d:", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"D:\"))
        );
        assert_eq!(
            normalize_local_path_input(r"D:\", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"D:\"))
        );
        assert_eq!(
            normalize_local_path_input("e:/", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"E:\"))
        );
        assert_eq!(
            normalize_local_path_input("e:///", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"E:\"))
        );

        // Non-C: drive subdirectories with mixed slashes, trailing slash, dot segments, quotes
        assert_eq!(
            normalize_local_path_input(r"d:\projects", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"D:\projects"))
        );
        assert_eq!(
            normalize_local_path_input("E:/data/logs/", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"E:\data\logs"))
        );
        assert_eq!(
            normalize_local_path_input("d:work/app", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"D:\work\app"))
        );
        assert_eq!(
            normalize_local_path_input(r#""F:\My Files\release\""#, Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"F:\My Files\release"))
        );
        assert_eq!(
            normalize_local_path_input(r"D:\a\b\..\c\.", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"D:\a\c"))
        );
        assert_eq!(
            normalize_local_path_input(r"D:\..\..\..", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"D:\"))
        );

        // Root-relative and relative paths resolve on the active drive (not hardcoded to C:)
        assert_eq!(
            normalize_local_path_input(r"\", Some(home), Some(cur_d), true),
            Some(PathBuf::from(r"D:\"))
        );
        assert_eq!(
            normalize_local_path_input("/archive", Some(home), Some(cur_d), true),
            Some(PathBuf::from(r"D:\archive"))
        );
        assert_eq!(
            normalize_local_path_input("../other", Some(home), Some(cur_d), true),
            Some(PathBuf::from(r"D:\projects\other"))
        );

        // UNC shares and verbatim paths
        assert_eq!(
            normalize_local_path_input(r"\\nas\share\backups\", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"\\nas\share\backups"))
        );
        assert_eq!(
            normalize_local_path_input("//nas/share/a/../b/", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"\\nas\share\b"))
        );
        assert_eq!(
            normalize_local_path_input(r"\\nas\share\..", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"\\nas\share"))
        );
        assert_eq!(
            normalize_local_path_input(r"\\?\e:", Some(home), Some(cur_c), true),
            Some(PathBuf::from(r"\\?\E:\"))
        );

        // Tilde expansion
        assert_eq!(
            normalize_local_path_input("~", Some(home), Some(cur_d), true),
            Some(PathBuf::from(r"C:\Users\orangel"))
        );
        assert_eq!(
            normalize_local_path_input("~/Downloads", Some(home), Some(cur_d), true),
            Some(PathBuf::from(r"C:\Users\orangel\Downloads"))
        );

        // Blank / quote-only inputs return None
        assert_eq!(
            normalize_local_path_input("   ", Some(home), Some(cur_c), true),
            None
        );
        assert_eq!(
            normalize_local_path_input("\"\"", Some(home), Some(cur_c), true),
            None
        );
    }

    #[test]
    fn parent_navigation_climbs_to_drives_root_on_windows_and_stops_at_slash_on_unix() {
        // Windows: subdir -> drive root -> virtual DrivesRoot -> None
        assert_eq!(
            resolve_local_parent_for_platform(Path::new(r"C:\Users\orangel"), false, true),
            LocalParentTarget::Directory(PathBuf::from(r"C:\Users"))
        );
        assert_eq!(
            resolve_local_parent_for_platform(Path::new(r"C:\Users"), false, true),
            LocalParentTarget::Directory(PathBuf::from(r"C:\"))
        );
        assert_eq!(
            resolve_local_parent_for_platform(Path::new(r"C:\"), false, true),
            LocalParentTarget::DrivesRoot
        );
        assert_eq!(
            resolve_local_parent_for_platform(Path::new(r"D:\"), false, true),
            LocalParentTarget::DrivesRoot
        );
        assert_eq!(
            resolve_local_parent_for_platform(Path::new("e:"), false, true),
            LocalParentTarget::DrivesRoot
        );
        assert_eq!(
            resolve_local_parent_for_platform(Path::new(r"C:\"), true, true),
            LocalParentTarget::None
        );

        // Windows UNC shares also step up to share root, then DrivesRoot
        assert_eq!(
            resolve_local_parent_for_platform(Path::new(r"\\nas\share\docs"), false, true),
            LocalParentTarget::Directory(PathBuf::from(r"\\nas\share"))
        );
        assert_eq!(
            resolve_local_parent_for_platform(Path::new(r"\\nas\share"), false, true),
            LocalParentTarget::DrivesRoot
        );

        // Unix / macOS: subdir -> / -> None
        assert_eq!(
            resolve_local_parent_for_platform(Path::new("/Users/dev/project"), false, false),
            LocalParentTarget::Directory(PathBuf::from("/Users/dev"))
        );
        assert_eq!(
            resolve_local_parent_for_platform(Path::new("/Users"), false, false),
            LocalParentTarget::Directory(PathBuf::from("/"))
        );
        assert_eq!(
            resolve_local_parent_for_platform(Path::new("/"), false, false),
            LocalParentTarget::None
        );
    }

    #[test]
    fn normalize_unix_paths_handles_tilde_and_relative_segments() {
        let home = Path::new("/home/dev");
        let cur = Path::new("/srv/app");

        assert_eq!(
            normalize_local_path_input("/var//log/../www/", Some(home), Some(cur), false),
            Some(PathBuf::from("/var/www"))
        );
        assert_eq!(
            normalize_local_path_input("~/projects/pawsh/", Some(home), Some(cur), false),
            Some(PathBuf::from("/home/dev/projects/pawsh"))
        );
        assert_eq!(
            normalize_local_path_input("logs/2026", Some(home), Some(cur), false),
            Some(PathBuf::from("/srv/app/logs/2026"))
        );
    }

    #[cfg(windows)]
    #[test]
    fn enumerate_windows_drives_finds_at_least_one_existing_drive() {
        let drives = enumerate_windows_drives();
        assert!(
            !drives.is_empty(),
            "Windows host must expose at least one logical drive"
        );
        assert!(
            drives
                .iter()
                .all(|d| is_windows_drive_root_str(&d.to_string_lossy())),
            "every enumerated drive must be a canonical drive root: {drives:?}"
        );
    }
}
