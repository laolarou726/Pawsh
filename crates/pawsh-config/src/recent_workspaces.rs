//! Persisted recent and pinned local workspace folders (`recent_workspaces.json`) and atomic
//! [`RecentWorkspacesStore`].
//!
//! Stores up to [`MAX_RECENT_WORKSPACE_FOLDERS`] (`6`) most recently opened unpinned workspace
//! folders alongside any user-starred (pinned) folders so users can quickly reopen or split into
//! previous workspaces from the New Local Session dropdown menu.

use crate::store::ConfigError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Current schema version for persisted `recent_workspaces.json` files.
pub const RECENT_WORKSPACES_VERSION: u32 = 1;

/// Maximum number of unpinned recently opened workspace folders retained automatically.
pub const MAX_RECENT_WORKSPACE_FOLDERS: usize = 6;

/// Defensive upper bound on pinned workspace folders loaded from disk.
pub const MAX_PINNED_WORKSPACE_FOLDERS: usize = 64;

const fn default_schema_version() -> u32 {
    RECENT_WORKSPACES_VERSION
}

/// Normalizes a raw local workspace folder path into a clean display path.
///
/// - Trims surrounding whitespace and rejects empty or control-character paths.
/// - Strips Windows verbatim prefixes (`\\?\UNC\server\share` -> `\\server\share`,
///   `\\?\E:\GitHub\Pawsh` -> `E:\GitHub\Pawsh`).
/// - Normalizes Windows drive-letter paths to backslashes (`E:/GitHub/Pawsh` -> `E:\GitHub\Pawsh`).
/// - Strips redundant trailing separators while preserving root paths (`/`, `C:\`, `\\srv\share`).
pub fn normalize_workspace_folder_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }

    // Strip Windows extended-length verbatim prefixes emitted by `std::fs::canonicalize`.
    let stripped = if let Some(unc) = trimmed
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| trimmed.strip_prefix(r"\\?\unc\"))
    {
        format!(r"\\{unc}")
    } else if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        trimmed.to_string()
    };

    if stripped.is_empty() {
        return None;
    }

    let bytes = stripped.as_bytes();
    let is_windows_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    let is_unc = stripped.starts_with(r"\\") && stripped.len() > 2;

    if is_windows_drive {
        let mut norm = stripped.replace('/', r"\");
        // Normalize drive letter to uppercase for consistent display (`e:\foo` -> `E:\foo`).
        if let Some(first) = norm.as_bytes().first().copied()
            && first.is_ascii_lowercase()
        {
            let upper = first.to_ascii_uppercase() as char;
            norm.replace_range(0..1, &upper.to_string());
        }
        // Collapse consecutive backslashes after the drive prefix.
        let mut collapsed = String::with_capacity(norm.len());
        let mut prev_sep = false;
        for ch in norm.chars() {
            if ch == '\\' {
                if !prev_sep {
                    collapsed.push(ch);
                }
                prev_sep = true;
            } else {
                collapsed.push(ch);
                prev_sep = false;
            }
        }
        // Keep `C:\` intact for drive roots; strip trailing `\` on subdirectories.
        if collapsed.len() == 2 {
            collapsed.push('\\');
        } else {
            while collapsed.len() > 3 && collapsed.ends_with('\\') {
                collapsed.pop();
            }
        }
        return Some(collapsed);
    }

    if is_unc {
        let rest = &stripped[2..].replace('/', r"\");
        let mut collapsed = String::from(r"\\");
        let mut prev_sep = false;
        for ch in rest.chars() {
            if ch == '\\' {
                if !prev_sep {
                    collapsed.push(ch);
                }
                prev_sep = true;
            } else {
                collapsed.push(ch);
                prev_sep = false;
            }
        }
        while collapsed.len() > 2 && collapsed.ends_with('\\') {
            collapsed.pop();
        }
        return (collapsed.len() > 2).then_some(collapsed);
    }

    // POSIX path: collapse consecutive `/` and strip trailing `/` except for root `/`.
    let mut collapsed = String::with_capacity(stripped.len());
    let mut prev_slash = false;
    for ch in stripped.chars() {
        if ch == '/' {
            if !prev_slash {
                collapsed.push(ch);
            }
            prev_slash = true;
        } else {
            collapsed.push(ch);
            prev_slash = false;
        }
    }
    while collapsed.len() > 1 && collapsed.ends_with('/') {
        collapsed.pop();
    }
    (!collapsed.is_empty()).then_some(collapsed)
}

/// Computes a stable comparison key for deduplicating workspace folder paths.
///
/// Case-insensitive on Windows paths (drive letters / UNC) and when compiled for Windows;
/// case-sensitive on POSIX paths on Unix platforms.
pub fn workspace_folder_comparison_key(path: &str) -> String {
    let normalized =
        normalize_workspace_folder_path(path).unwrap_or_else(|| path.trim().to_string());
    let bytes = normalized.as_bytes();
    let is_windows_style = (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        || normalized.starts_with(r"\\");
    if cfg!(windows) || is_windows_style {
        normalized.to_ascii_lowercase()
    } else {
        normalized
    }
}

/// Single saved workspace folder entry displayed in the New Local Session dropdown menu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceFolderEntry {
    /// Clean normalized local folder path (e.g. `E:\GitHub\Pawsh` or `/Users/dev/Pawsh`).
    pub path: String,
    /// `true` when the user starred/pinned this folder so it stays anchored at the top.
    #[serde(default)]
    pub pinned: bool,
    /// Unix epoch milliseconds when this folder was most recently opened with Pawsh.
    #[serde(default)]
    pub last_opened_epoch_ms: u64,
    /// Unix epoch milliseconds when this folder was pinned (used for stable pinned ordering).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_at_epoch_ms: Option<u64>,
}

impl WorkspaceFolderEntry {
    /// Short folder name for the primary row label (e.g. `"Pawsh"` for `E:\GitHub\Pawsh`,
    /// or `"E:\"` / `"/"` for filesystem roots).
    pub fn display_name(&self) -> &str {
        let trimmed = self.path.trim_end_matches(['/', '\\']);
        if trimmed.is_empty() {
            return if self.path.is_empty() {
                "/"
            } else {
                self.path.as_str()
            };
        }
        // Windows drive root (`E:` after stripping trailing `\`) -> return `"E:\"`
        if trimmed.len() == 2
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
        {
            return self.path.as_str();
        }
        if let Some(pos) = trimmed.rfind(['/', '\\']) {
            let tail = &trimmed[pos + 1..];
            if !tail.is_empty() {
                return tail;
            }
        }
        trimmed
    }

    /// Compact parent path subtitle (replacing `home_dir` prefix with `~` when provided).
    pub fn parent_display(&self, home_dir: Option<&Path>) -> Option<String> {
        let trimmed = self.path.trim_end_matches(['/', '\\']);
        if trimmed.is_empty() {
            return None;
        }
        // Drive root (`E:\`) has no separate parent.
        if trimmed.len() == 2
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
        {
            return None;
        }
        let pos = trimmed.rfind(['/', '\\'])?;
        let raw_parent = if pos == 0 {
            "/"
        } else if pos == 2
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
        {
            // Keep trailing backslash on Windows drive roots (`E:\Pawsh` -> parent `E:\`).
            &self.path[..3]
        } else {
            &trimmed[..pos]
        };

        if raw_parent.is_empty() || raw_parent == r"\\" {
            return None;
        }

        if let Some(home) = home_dir
            && let Some(home_norm) = normalize_workspace_folder_path(&home.to_string_lossy())
        {
            let parent_key = workspace_folder_comparison_key(raw_parent);
            let home_key = workspace_folder_comparison_key(&home_norm);
            if parent_key == home_key {
                return Some("~".to_string());
            }
            let home_len = home_norm.len();
            if parent_key.starts_with(&home_key)
                && raw_parent.is_char_boundary(home_len)
                && raw_parent[home_len..]
                    .chars()
                    .next()
                    .is_some_and(|c| c == '/' || c == '\\')
            {
                return Some(format!("~{}", &raw_parent[home_len..]));
            }
        }

        Some(raw_parent.to_string())
    }
}

/// Persisted collection of pinned and recently opened local workspace folders.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentWorkspacesState {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub folders: Vec<WorkspaceFolderEntry>,
}

impl Default for RecentWorkspacesState {
    fn default() -> Self {
        Self {
            schema_version: RECENT_WORKSPACES_VERSION,
            folders: Vec::new(),
        }
    }
}

impl RecentWorkspacesState {
    /// Returns `true` when no workspace folders are saved.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    /// Returns `true` if `raw_path` is currently pinned (starred).
    pub fn is_pinned(&self, raw_path: &str) -> bool {
        let Some(norm) = normalize_workspace_folder_path(raw_path) else {
            return false;
        };
        let key = workspace_folder_comparison_key(&norm);
        self.folders
            .iter()
            .any(|entry| entry.pinned && workspace_folder_comparison_key(&entry.path) == key)
    }

    /// Records that `raw_path` was opened using Pawsh at `now_epoch_ms`.
    ///
    /// Deduplicates existing entries (preserving pinned status), refreshes `last_opened_epoch_ms`,
    /// keeps all pinned folders anchored at the top, and caps unpinned recent folders to
    /// [`MAX_RECENT_WORKSPACE_FOLDERS`] (`6`).
    pub fn record_opened(&mut self, raw_path: &str, now_epoch_ms: u64) -> bool {
        let Some(path) = normalize_workspace_folder_path(raw_path) else {
            return false;
        };
        let key = workspace_folder_comparison_key(&path);
        if let Some(existing) = self
            .folders
            .iter_mut()
            .find(|entry| workspace_folder_comparison_key(&entry.path) == key)
        {
            existing.path = path;
            existing.last_opened_epoch_ms = existing.last_opened_epoch_ms.max(now_epoch_ms);
            if now_epoch_ms > 0 {
                existing.last_opened_epoch_ms = now_epoch_ms;
            }
        } else {
            self.folders.push(WorkspaceFolderEntry {
                path,
                pinned: false,
                last_opened_epoch_ms: now_epoch_ms,
                pinned_at_epoch_ms: None,
            });
        }
        self.normalize_in_place();
        true
    }

    /// Toggles the starred/pinned state for `raw_path`, returning the new pinned state (`Some(bool)`)
    /// or `None` if `raw_path` was not present in the saved list.
    pub fn toggle_pin(&mut self, raw_path: &str, now_epoch_ms: u64) -> Option<bool> {
        let norm = normalize_workspace_folder_path(raw_path)?;
        let key = workspace_folder_comparison_key(&norm);
        let entry = self
            .folders
            .iter_mut()
            .find(|entry| workspace_folder_comparison_key(&entry.path) == key)?;
        let next_pinned = !entry.pinned;
        entry.pinned = next_pinned;
        entry.pinned_at_epoch_ms = if next_pinned {
            Some(now_epoch_ms)
        } else {
            None
        };
        self.normalize_in_place();
        Some(next_pinned)
    }

    /// Removes `raw_path` from the saved list, returning `true` if an entry was removed.
    pub fn remove(&mut self, raw_path: &str) -> bool {
        let Some(norm) = normalize_workspace_folder_path(raw_path) else {
            return false;
        };
        let key = workspace_folder_comparison_key(&norm);
        let before = self.folders.len();
        self.folders
            .retain(|entry| workspace_folder_comparison_key(&entry.path) != key);
        self.folders.len() != before
    }

    /// Normalizes, deduplicates, orders (pinned first in stable pin order, then up to
    /// [`MAX_RECENT_WORKSPACE_FOLDERS`] unpinned folders ordered newest-first), and clamps
    /// `self` in place.
    pub fn normalize_in_place(&mut self) {
        self.schema_version = RECENT_WORKSPACES_VERSION;
        let mut deduped: HashMap<String, WorkspaceFolderEntry> =
            HashMap::with_capacity(self.folders.len());

        for entry in self.folders.drain(..) {
            let Some(norm_path) = normalize_workspace_folder_path(&entry.path) else {
                continue;
            };
            let key = workspace_folder_comparison_key(&norm_path);
            let candidate = WorkspaceFolderEntry {
                path: norm_path,
                pinned: entry.pinned,
                last_opened_epoch_ms: entry.last_opened_epoch_ms,
                pinned_at_epoch_ms: if entry.pinned {
                    entry
                        .pinned_at_epoch_ms
                        .or(Some(entry.last_opened_epoch_ms))
                } else {
                    None
                },
            };
            if let Some(existing) = deduped.get_mut(&key) {
                let merged_pinned = existing.pinned || candidate.pinned;
                let merged_pinned_at = if merged_pinned {
                    match (existing.pinned_at_epoch_ms, candidate.pinned_at_epoch_ms) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => Some(
                            existing
                                .last_opened_epoch_ms
                                .max(candidate.last_opened_epoch_ms),
                        ),
                    }
                } else {
                    None
                };
                if candidate.last_opened_epoch_ms >= existing.last_opened_epoch_ms {
                    existing.path = candidate.path;
                    existing.last_opened_epoch_ms = candidate.last_opened_epoch_ms;
                }
                existing.pinned = merged_pinned;
                existing.pinned_at_epoch_ms = merged_pinned_at;
            } else {
                deduped.insert(key, candidate);
            }
        }

        let mut pinned = Vec::new();
        let mut recent = Vec::new();
        for entry in deduped.into_values() {
            if entry.pinned {
                pinned.push(entry);
            } else {
                recent.push(entry);
            }
        }

        // Pinned entries stay in stable pin-timestamp order so clicking a pinned workspace
        // never shuffles the user's pinned slots.
        pinned.sort_by(|a, b| {
            let a_pin = a.pinned_at_epoch_ms.unwrap_or(a.last_opened_epoch_ms);
            let b_pin = b.pinned_at_epoch_ms.unwrap_or(b.last_opened_epoch_ms);
            a_pin.cmp(&b_pin).then_with(|| a.path.cmp(&b.path))
        });
        pinned.truncate(MAX_PINNED_WORKSPACE_FOLDERS);

        // Recent unpinned entries are ordered most-recently-opened first and capped at 6.
        recent.sort_by(|a, b| {
            b.last_opened_epoch_ms
                .cmp(&a.last_opened_epoch_ms)
                .then_with(|| a.path.cmp(&b.path))
        });
        recent.truncate(MAX_RECENT_WORKSPACE_FOLDERS);

        self.folders.reserve(pinned.len() + recent.len());
        self.folders.extend(pinned);
        self.folders.extend(recent);
    }

    /// Returns a normalized, deduplicated, and bounded copy of `self`.
    pub fn normalized(&self) -> Self {
        let mut copy = self.clone();
        copy.normalize_in_place();
        copy
    }
}

/// Atomic JSON persistence store for [`RecentWorkspacesState`]
/// (`<config_root>/recent_workspaces.json`).
#[derive(Clone, Debug)]
pub struct RecentWorkspacesStore {
    path: PathBuf,
}

impl RecentWorkspacesStore {
    /// Creates a store persisting to `<config_root>/recent_workspaces.json`.
    pub fn in_config_dir(config_root: impl AsRef<Path>) -> Self {
        Self {
            path: config_root.as_ref().join("recent_workspaces.json"),
        }
    }

    /// Creates a store targeting an explicit file path.
    pub fn at_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads persisted [`RecentWorkspacesState`], returning `Ok(None)` if the file does not exist.
    pub fn load(&self) -> Result<Option<RecentWorkspacesState>, ConfigError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let raw = std::fs::read_to_string(&self.path).map_err(|source| ConfigError::Io {
            path: self.path.clone(),
            source,
        })?;
        let parsed: RecentWorkspacesState = serde_json::from_str(&raw)?;
        Ok(Some(parsed.normalized()))
    }

    /// Loads persisted [`RecentWorkspacesState`], falling back to default on missing file or error.
    pub fn load_or_default(&self) -> RecentWorkspacesState {
        match self.load() {
            Ok(Some(state)) => state,
            Ok(None) => RecentWorkspacesState::default(),
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %self.path.display(),
                    "failed to load recent workspaces; starting with empty list"
                );
                RecentWorkspacesState::default()
            }
        }
    }

    /// Atomically persists `state` to disk via write-temp-and-rename.
    pub fn save(&self, state: &RecentWorkspacesState) -> Result<(), ConfigError> {
        let normalized = state.normalized();
        let bytes = serde_json::to_vec_pretty(&normalized)?;
        pawsh_core::fs::atomic_write(&self.path, &bytes).map_err(|source| ConfigError::Io {
            path: self.path.clone(),
            source,
        })
    }

    /// Removes the persisted recent workspaces file if it exists.
    pub fn clear(&self) -> Result<(), ConfigError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(ConfigError::Io {
                path: self.path.clone(),
                source,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConfigStore;
    use tempfile::TempDir;

    #[test]
    fn path_normalization_handles_windows_verbatim_posix_and_roots() {
        assert_eq!(
            normalize_workspace_folder_path(r"\\?\E:\GitHub\Pawsh\"),
            Some(r"E:\GitHub\Pawsh".to_string())
        );
        assert_eq!(
            normalize_workspace_folder_path("e:/GitHub//Pawsh/"),
            Some(r"E:\GitHub\Pawsh".to_string())
        );
        assert_eq!(
            normalize_workspace_folder_path(r"\\?\UNC\server\share\repo\"),
            Some(r"\\server\share\repo".to_string())
        );
        assert_eq!(
            normalize_workspace_folder_path("c:"),
            Some(r"C:\".to_string())
        );
        assert_eq!(
            normalize_workspace_folder_path(r"C:\"),
            Some(r"C:\".to_string())
        );
        assert_eq!(
            normalize_workspace_folder_path("/Users/dev/code/pawsh///"),
            Some("/Users/dev/code/pawsh".to_string())
        );
        assert_eq!(normalize_workspace_folder_path("/"), Some("/".to_string()));
        assert_eq!(normalize_workspace_folder_path("   "), None);
        assert_eq!(normalize_workspace_folder_path("bad\0path"), None);
    }

    #[test]
    fn entry_display_name_and_parent_abbreviate_home() {
        let win = WorkspaceFolderEntry {
            path: r"E:\GitHub\Pawsh".to_string(),
            pinned: false,
            last_opened_epoch_ms: 1,
            pinned_at_epoch_ms: None,
        };
        assert_eq!(win.display_name(), "Pawsh");
        assert_eq!(win.parent_display(None).as_deref(), Some(r"E:\GitHub"));

        let win_root_child = WorkspaceFolderEntry {
            path: r"E:\Pawsh".to_string(),
            pinned: false,
            last_opened_epoch_ms: 1,
            pinned_at_epoch_ms: None,
        };
        assert_eq!(win_root_child.display_name(), "Pawsh");
        assert_eq!(win_root_child.parent_display(None).as_deref(), Some(r"E:\"));

        let win_drive = WorkspaceFolderEntry {
            path: r"E:\".to_string(),
            pinned: false,
            last_opened_epoch_ms: 1,
            pinned_at_epoch_ms: None,
        };
        assert_eq!(win_drive.display_name(), r"E:\");
        assert_eq!(win_drive.parent_display(None), None);

        let home = Path::new("/Users/alice");
        let posix = WorkspaceFolderEntry {
            path: "/Users/alice/projects/pawsh".to_string(),
            pinned: false,
            last_opened_epoch_ms: 1,
            pinned_at_epoch_ms: None,
        };
        assert_eq!(posix.display_name(), "pawsh");
        assert_eq!(
            posix.parent_display(Some(home)).as_deref(),
            Some("~/projects")
        );

        let direct_home_child = WorkspaceFolderEntry {
            path: "/Users/alice/pawsh".to_string(),
            pinned: false,
            last_opened_epoch_ms: 1,
            pinned_at_epoch_ms: None,
        };
        assert_eq!(
            direct_home_child.parent_display(Some(home)).as_deref(),
            Some("~")
        );
    }

    #[test]
    fn recent_workspaces_caps_unpinned_at_six_and_preserves_pinned_at_top() {
        let mut state = RecentWorkspacesState::default();
        for idx in 1..=8u64 {
            assert!(state.record_opened(&format!("/work/proj-{idx}"), idx * 1000));
        }

        // Only the last 6 opened folders remain, ordered newest first.
        let paths: Vec<&str> = state.folders.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "/work/proj-8",
                "/work/proj-7",
                "/work/proj-6",
                "/work/proj-5",
                "/work/proj-4",
                "/work/proj-3",
            ]
        );

        // Star/pin proj-4 and proj-6 -> both stay anchored at the top in pin order.
        assert_eq!(state.toggle_pin("/work/proj-4", 9_000), Some(true));
        assert_eq!(state.toggle_pin("/work/proj-6", 10_000), Some(true));
        assert!(state.is_pinned("/work/proj-4"));
        assert!(state.is_pinned("/work/proj-6"));

        let pinned_paths: Vec<&str> = state
            .folders
            .iter()
            .filter(|f| f.pinned)
            .map(|f| f.path.as_str())
            .collect();
        assert_eq!(pinned_paths, vec!["/work/proj-4", "/work/proj-6"]);

        // Opening 6 brand-new folders never evicts pinned folders, while unpinned stays capped at 6.
        for idx in 9..=14u64 {
            assert!(state.record_opened(&format!("/work/proj-{idx}"), idx * 1000));
        }
        let all_paths: Vec<&str> = state.folders.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            all_paths,
            vec![
                "/work/proj-4",
                "/work/proj-6",
                "/work/proj-14",
                "/work/proj-13",
                "/work/proj-12",
                "/work/proj-11",
                "/work/proj-10",
                "/work/proj-9",
            ]
        );

        // Re-opening a pinned folder updates its timestamp without losing its pin or shuffling pins.
        assert!(state.record_opened("/work/proj-4", 99_000));
        assert!(state.folders[0].pinned);
        assert_eq!(state.folders[0].path, "/work/proj-4");
        assert_eq!(state.folders[0].last_opened_epoch_ms, 99_000);
        assert_eq!(state.folders[1].path, "/work/proj-6");

        // Unpinning proj-4 moves it back to unpinned recent (at the top due to 99_000 timestamp)
        // and trims unpinned recent back to 6 (evicting proj-9).
        assert_eq!(state.toggle_pin("/work/proj-4", 100_000), Some(false));
        let after_unpin: Vec<&str> = state.folders.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            after_unpin,
            vec![
                "/work/proj-6",
                "/work/proj-4",
                "/work/proj-14",
                "/work/proj-13",
                "/work/proj-12",
                "/work/proj-11",
                "/work/proj-10",
            ]
        );
    }

    #[test]
    fn windows_case_and_separator_variants_deduplicate_cleanly() {
        let mut state = RecentWorkspacesState::default();
        assert!(state.record_opened(r"e:/GitHub/Pawsh/", 100));
        assert_eq!(state.toggle_pin(r"E:\github\pawsh", 200), Some(true));
        assert!(state.record_opened(r"\\?\E:\GitHub\Pawsh", 300));
        assert_eq!(state.folders.len(), 1);
        assert_eq!(state.folders[0].path, r"E:\GitHub\Pawsh");
        assert!(state.folders[0].pinned);
        assert_eq!(state.folders[0].last_opened_epoch_ms, 300);
    }

    #[test]
    fn recent_workspaces_store_atomic_roundtrip_via_config_store() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        assert_eq!(store.load_recent_workspaces().unwrap(), None);

        let mut state = RecentWorkspacesState::default();
        state.record_opened(r"E:\GitHub\Pawsh", 1_000);
        state.record_opened(r"E:\GitHub\Other", 2_000);
        state.toggle_pin(r"E:\GitHub\Pawsh", 3_000);

        store.save_recent_workspaces(&state).unwrap();
        let loaded = store.load_recent_workspaces().unwrap().unwrap();
        assert_eq!(loaded, state);

        // Atomic write leaves no stray temp files alongside recent_workspaces.json
        let entries: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        assert_eq!(entries, vec!["recent_workspaces.json".to_string()]);

        store.recent_workspaces_store().clear().unwrap();
        assert_eq!(store.load_recent_workspaces().unwrap(), None);
    }
}
