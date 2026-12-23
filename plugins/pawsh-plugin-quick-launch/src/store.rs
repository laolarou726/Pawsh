//! Atomic JSON persistence (`<config_root>/quick_launch_history.json`) with cross-window and
//! cross-process merge-on-save plus initial seeding from Core's `recent_workspaces.json`.

use crate::state::{QuickLaunchHistoryFile, build_local_folder_entry};
use parking_lot::Mutex;
use pawsh_config::RecentWorkspacesStore;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Filename stored inside Pawsh's `<config_root>` directory.
pub const QUICK_LAUNCH_HISTORY_FILENAME: &str = "quick_launch_history.json";

static STORE_IO_LOCK: Mutex<()> = Mutex::new(());
static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Atomic persistence store for [`QuickLaunchHistoryFile`].
#[derive(Clone, Debug)]
pub struct QuickLaunchStore {
    path: PathBuf,
    config_root: PathBuf,
}

impl QuickLaunchStore {
    /// Creates a store rooted at `<config_root>/quick_launch_history.json`.
    #[must_use]
    pub fn in_config_dir(config_root: impl AsRef<Path>) -> Self {
        let root = config_root.as_ref().to_path_buf();
        Self {
            path: root.join(QUICK_LAUNCH_HISTORY_FILENAME),
            config_root: root,
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads history from disk; if the history file does not exist yet, seeds initial local
    /// workspace folders from Core's `<config_root>/recent_workspaces.json` when available.
    #[must_use]
    pub fn load_or_seed(&self) -> QuickLaunchHistoryFile {
        let _guard = STORE_IO_LOCK.lock();
        if let Some(loaded) = self.read_unlocked() {
            return loaded;
        }
        let mut seeded = QuickLaunchHistoryFile::default();
        let recent_store = RecentWorkspacesStore::in_config_dir(&self.config_root);
        if let Ok(Some(recent_ws)) = recent_store.load() {
            for folder in recent_ws.folders {
                if let Some(entry) = build_local_folder_entry(
                    &folder.path,
                    folder.pinned,
                    folder.last_opened_epoch_ms,
                    folder.pinned_at_epoch_ms,
                ) {
                    seeded.entries.push(entry);
                }
            }
            seeded.normalize_in_place();
        }
        seeded
    }

    /// Reads the history file from disk without seeding.
    #[must_use]
    pub fn load_raw(&self) -> Option<QuickLaunchHistoryFile> {
        let _guard = STORE_IO_LOCK.lock();
        self.read_unlocked()
    }

    /// Merges with any concurrent writes on disk (excluding `explicitly_removed` IDs), persists
    /// atomically via write-temp-and-rename, and updates `state` with the merged result.
    pub fn save_merged(
        &self,
        state: &mut QuickLaunchHistoryFile,
        explicitly_removed: &HashSet<String>,
        replace_entirely: bool,
    ) -> std::io::Result<()> {
        let _guard = STORE_IO_LOCK.lock();
        if !replace_entirely && let Some(disk_state) = self.read_unlocked() {
            state.merge_from(&disk_state, explicitly_removed);
        } else {
            state.normalize_in_place();
        }
        let payload = serde_json::to_vec_pretty(state)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        atomic_write_bytes(&self.path, &payload)
    }

    fn read_unlocked(&self) -> Option<QuickLaunchHistoryFile> {
        if !self.path.is_file() {
            return None;
        }
        match std::fs::read_to_string(&self.path) {
            Ok(raw) => match serde_json::from_str::<QuickLaunchHistoryFile>(&raw) {
                Ok(mut parsed) => {
                    parsed.normalize_in_place();
                    Some(parsed)
                }
                Err(err) => {
                    tracing::warn!(
                        ?err,
                        path = %self.path.display(),
                        "failed to parse quick_launch_history.json; ignoring corrupt file"
                    );
                    None
                }
            },
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %self.path.display(),
                    "failed to read quick_launch_history.json"
                );
                None
            }
        }
    }
}

/// Atomically writes `bytes` to `target` using a unique temp file in the same directory + rename.
pub fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("quick_launch");
    let tmp_name = format!(".{file_name}.tmp.{}.{seq}", std::process::id());
    let tmp_path = target.with_file_name(tmp_name);

    {
        let mut file = std::fs::File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }

    match std::fs::rename(&tmp_path, target) {
        Ok(()) => Ok(()),
        Err(rename_err) => {
            #[cfg(target_os = "windows")]
            {
                // On Windows, `rename` can occasionally fail if an indexer holds the destination
                // momentarily; remove-then-rename fallback cleanly replaces the target.
                if target.exists() {
                    let _ = std::fs::remove_file(target);
                    if std::fs::rename(&tmp_path, target).is_ok() {
                        return Ok(());
                    }
                }
            }
            let _ = std::fs::remove_file(&tmp_path);
            Err(rename_err)
        }
    }
}
