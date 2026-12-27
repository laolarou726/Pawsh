//! Post-update health-check sentinel, atomic artifact backup/restore, and automatic rollback
//! state machine for Pawsh's cross-platform auto-updater (`P6.2`).
//!
//! Design:
//! 1. Before an in-place update replaces an installed binary or macOS `.app` bundle, the previous
//!    working artifact is copied into `<updates_dir>/rollback-backup/v<prev>/<name>` and an
//!    atomic `pending-update.json` sentinel is persisted (`attempt_count = 0`, `max_attempts = 1`).
//! 2. On startup of the newly installed version, [`evaluate_startup_health`] increments
//!    `attempt_count` to `1` and returns [`StartupHealthOutcome::PendingConfirmation`].
//! 3. Once the main workbench mounts cleanly and survives the stability window (or exits cleanly
//!    after workbench initialization), [`mark_startup_healthy`] deletes `pending-update.json` and
//!    removes the rollback backup.
//! 4. If the new version crashes, panics, or exits abnormally before becoming healthy, either:
//!    - The detached platform relaunch helper detects the early exit within `health_window_secs`
//!      and restores the backup immediately, writing `rollback-notice.json`, OR
//!    - On the next startup, [`evaluate_startup_health`] sees `attempt_count >= max_attempts`,
//!      restores the backup atomically, writes `rollback-notice.json`, and deletes
//!      `pending-update.json` (guaranteeing rollback can NEVER loop infinitely).

use crate::updater::github::UpdateError;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

/// Current schema version for `pending-update.json` and `rollback-notice.json`.
pub const HEALTH_SCHEMA_VERSION: u32 = 1;

/// Filename of the pending-update health-check sentinel under `<config_root>/updates/`.
pub const PENDING_UPDATE_FILE: &str = "pending-update.json";

/// Filename of the persisted post-rollback user notification under `<config_root>/updates/`.
pub const ROLLBACK_NOTICE_FILE: &str = "rollback-notice.json";

/// Subdirectory holding preserved pre-update binaries/bundles under `<config_root>/updates/`.
pub const ROLLBACK_BACKUP_DIR: &str = "rollback-backup";

/// Default post-update stability confirmation window in seconds.
pub const DEFAULT_HEALTH_WINDOW_SECS: u64 = 15;

/// Default maximum startup attempts before triggering automatic rollback (prevents loops).
pub const DEFAULT_MAX_ATTEMPTS: u32 = 1;

/// Hard cap on sentinel/notice JSON file size to prevent unbounded allocation on corrupt files.
const MAX_STATE_JSON_BYTES: u64 = 64 * 1024;

/// Maximum recursive directory nesting when backing up or restoring a bundle (e.g. `.app`).
const MAX_BUNDLE_COPY_DEPTH: usize = 32;

/// Atomic sentinel written before replacing the installed Pawsh binary/bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingUpdateSentinel {
    pub schema_version: u32,
    pub previous_version: String,
    pub target_version: String,
    pub backup_path: PathBuf,
    pub install_path: PathBuf,
    pub launched_at_utc: u64,
    pub attempt_count: u32,
    #[serde(default = "default_max_attempts")]
    pub max_attempts: u32,
    #[serde(default = "default_health_window_secs")]
    pub health_window_secs: u64,
    #[serde(default)]
    pub is_directory: bool,
}

const fn default_max_attempts() -> u32 {
    DEFAULT_MAX_ATTEMPTS
}

const fn default_health_window_secs() -> u64 {
    DEFAULT_HEALTH_WINDOW_SECS
}

impl PendingUpdateSentinel {
    /// Creates a new sentinel with standard defaults (`attempt_count = 0`, `max_attempts = 1`,
    /// `health_window_secs = 15`).
    #[must_use]
    pub fn new(
        previous_version: impl Into<String>,
        target_version: impl Into<String>,
        backup_path: PathBuf,
        install_path: PathBuf,
        is_directory: bool,
        now_utc: u64,
    ) -> Self {
        Self {
            schema_version: HEALTH_SCHEMA_VERSION,
            previous_version: previous_version.into(),
            target_version: target_version.into(),
            backup_path,
            install_path,
            launched_at_utc: now_utc,
            attempt_count: 0,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            health_window_secs: DEFAULT_HEALTH_WINDOW_SECS,
            is_directory,
        }
    }

    /// Returns the bounded health stability window (`1..=120` seconds).
    #[must_use]
    pub fn clamped_health_window(&self) -> Duration {
        Duration::from_secs(self.health_window_secs.clamp(1, 120))
    }

    /// Returns the effective maximum startup attempts (at least `1`).
    #[must_use]
    pub fn effective_max_attempts(&self) -> u32 {
        self.max_attempts.max(1)
    }
}

/// Cause recorded when an automatic post-update rollback completes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RollbackReason {
    /// The updated binary exited abnormally during the post-relaunch health window.
    EarlyExit,
    /// The updated version failed to complete healthy startup on its prior launch.
    StartupCrash,
    /// Exceeded maximum startup attempts without confirming health.
    MaxAttemptsExceeded,
}

/// Persistent marker displayed as a bilingual notice banner on the next launch after rollback.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackNotice {
    pub schema_version: u32,
    pub failed_version: String,
    pub restored_version: String,
    pub reason: RollbackReason,
    pub rolled_back_at_utc: u64,
}

impl RollbackNotice {
    /// Constructs a new schema-v1 [`RollbackNotice`].
    #[must_use]
    pub fn new(
        failed_version: impl Into<String>,
        restored_version: impl Into<String>,
        reason: RollbackReason,
        rolled_back_at_utc: u64,
    ) -> Self {
        Self {
            schema_version: HEALTH_SCHEMA_VERSION,
            failed_version: failed_version.into(),
            restored_version: restored_version.into(),
            reason,
            rolled_back_at_utc,
        }
    }
}

/// Deterministic outcome returned by [`evaluate_startup_health`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartupHealthOutcome {
    /// No pending update sentinel exists; normal launch.
    NoPendingUpdate,
    /// First allowed launch of the newly updated version; arm stability confirmation timer.
    PendingConfirmation {
        sentinel: PendingUpdateSentinel,
        window: Duration,
    },
    /// Previous version was automatically restored and `rollback-notice.json` persisted.
    RolledBack {
        notice: RollbackNotice,
        /// Non-`None` when the running binary itself was just replaced on disk and should
        /// optionally relaunch the restored artifact.
        relaunch_path: Option<PathBuf>,
    },
    /// Sentinel was corrupt, schema-incompatible, or referenced a missing backup; cleaned up
    /// safely so startup can never loop infinitely.
    RecoveredCorruptSentinel { reason: String },
}

/// Path to `pending-update.json` inside `updates_dir`.
#[must_use]
pub fn pending_update_path(updates_dir: &Path) -> PathBuf {
    updates_dir.join(PENDING_UPDATE_FILE)
}

/// Path to `rollback-notice.json` inside `updates_dir`.
#[must_use]
pub fn rollback_notice_path(updates_dir: &Path) -> PathBuf {
    updates_dir.join(ROLLBACK_NOTICE_FILE)
}

/// Path to the `rollback-backup/` directory inside `updates_dir`.
#[must_use]
pub fn rollback_backup_root(updates_dir: &Path) -> PathBuf {
    updates_dir.join(ROLLBACK_BACKUP_DIR)
}

/// Returns `true` when `pending-update.json` currently exists on disk.
#[must_use]
pub fn has_pending_update_sentinel(updates_dir: &Path) -> bool {
    pending_update_path(updates_dir).is_file()
}

/// Sanitizes a version string for safe single-segment directory naming (`v1.10.0`).
fn sanitize_version_segment(version: &str) -> String {
    let cleaned: String = version
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.');
    if trimmed.is_empty() {
        "previous".to_string()
    } else {
        format!("v{trimmed}")
    }
}

/// Atomically writes a serializable JSON document to `dest` via [`pawsh_core::fs::atomic_write`]
/// (monotonic-counter sibling temp file + `sync_all` + atomic replace-in-place rename).
fn write_json_atomic<T: Serialize>(dest: &Path, value: &T) -> Result<(), UpdateError> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|err| UpdateError::Io(format!("failed to serialize updater state: {err}")))?;
    pawsh_core::fs::atomic_write(dest, &bytes).map_err(|err| UpdateError::Io(err.to_string()))
}

fn read_json_bounded<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
    let meta = std::fs::metadata(path).map_err(|err| format!("metadata error: {err}"))?;
    if meta.len() > MAX_STATE_JSON_BYTES {
        return Err(format!(
            "state file exceeded {MAX_STATE_JSON_BYTES} bytes cap"
        ));
    }
    let bytes = std::fs::read(path).map_err(|err| format!("read error: {err}"))?;
    serde_json::from_slice(&bytes).map_err(|err| format!("invalid JSON: {err}"))
}

/// Writes `pending-update.json` atomically inside `updates_dir`.
pub fn write_pending_update_sentinel(
    updates_dir: &Path,
    sentinel: &PendingUpdateSentinel,
) -> Result<PathBuf, UpdateError> {
    let path = pending_update_path(updates_dir);
    write_json_atomic(&path, sentinel)?;
    Ok(path)
}

/// Reads `pending-update.json` if present, returning `Ok(None)` when absent.
pub fn read_pending_update_sentinel(
    updates_dir: &Path,
) -> Result<Option<PendingUpdateSentinel>, String> {
    let path = pending_update_path(updates_dir);
    if !path.exists() {
        return Ok(None);
    }
    let sentinel: PendingUpdateSentinel = read_json_bounded(&path)?;
    if sentinel.schema_version != HEALTH_SCHEMA_VERSION {
        return Err(format!(
            "unsupported pending-update schema_version {}",
            sentinel.schema_version
        ));
    }
    validate_safe_sentinel_paths(&sentinel)?;
    Ok(Some(sentinel))
}

fn validate_safe_sentinel_paths(sentinel: &PendingUpdateSentinel) -> Result<(), String> {
    for (label, path) in [
        ("backup_path", &sentinel.backup_path),
        ("install_path", &sentinel.install_path),
    ] {
        if path.as_os_str().is_empty() {
            return Err(format!("{label} is empty"));
        }
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(format!("{label} contains parent traversal component"));
        }
    }
    Ok(())
}

/// Writes `rollback-notice.json` atomically inside `updates_dir`.
pub fn write_rollback_notice(
    updates_dir: &Path,
    notice: &RollbackNotice,
) -> Result<PathBuf, UpdateError> {
    let path = rollback_notice_path(updates_dir);
    write_json_atomic(&path, notice)?;
    Ok(path)
}

/// Loads an unread `rollback-notice.json` if present (removing corrupt files safely).
#[must_use]
pub fn load_rollback_notice(updates_dir: &Path) -> Option<RollbackNotice> {
    let path = rollback_notice_path(updates_dir);
    if !path.exists() {
        return None;
    }
    match read_json_bounded::<RollbackNotice>(&path) {
        Ok(notice) if notice.schema_version == HEALTH_SCHEMA_VERSION => Some(notice),
        Ok(other) => {
            tracing::warn!(
                schema_version = other.schema_version,
                "discarding rollback-notice.json with unsupported schema version"
            );
            let _ = std::fs::remove_file(&path);
            None
        }
        Err(reason) => {
            tracing::warn!(%reason, "discarding corrupt rollback-notice.json");
            let _ = std::fs::remove_file(&path);
            None
        }
    }
}

/// Deletes `rollback-notice.json` once the user dismisses the rollback banner.
pub fn clear_rollback_notice(updates_dir: &Path) {
    let path = rollback_notice_path(updates_dir);
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
}

/// Copies a single file or directory bundle into `<updates_dir>/rollback-backup/v<prev>/<name>`.
///
/// Uses sibling staging + rename so a partial backup is never mistaken for a complete backup.
pub fn backup_install_artifact(
    install_path: &Path,
    updates_dir: &Path,
    previous_version: &str,
) -> Result<(PathBuf, bool), UpdateError> {
    let meta = std::fs::metadata(install_path).map_err(|err| {
        UpdateError::Install(format!(
            "cannot inspect installed artifact {}: {err}",
            install_path.display()
        ))
    })?;
    let is_dir = meta.is_dir();
    let artifact_name = install_path
        .file_name()
        .ok_or_else(|| UpdateError::Install("install path has no filename".into()))?;

    let slot_dir =
        rollback_backup_root(updates_dir).join(sanitize_version_segment(previous_version));
    std::fs::create_dir_all(&slot_dir).map_err(|err| UpdateError::Io(err.to_string()))?;

    let final_backup = slot_dir.join(artifact_name);
    let stage_backup = slot_dir.join(format!(
        "{}.stage.{}",
        artifact_name.to_string_lossy(),
        std::process::id()
    ));

    remove_path_if_exists(&stage_backup);
    remove_path_if_exists(&final_backup);

    let copy_res = if is_dir {
        copy_dir_recursive(install_path, &stage_backup, 0)
    } else {
        copy_file_preserving_mode(install_path, &stage_backup)
    };
    if let Err(err) = copy_res {
        remove_path_if_exists(&stage_backup);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&stage_backup, &final_backup) {
        remove_path_if_exists(&stage_backup);
        return Err(UpdateError::Io(format!(
            "failed to finalize rollback backup: {err}"
        )));
    }

    Ok((final_backup, is_dir))
}

/// Restores a preserved backup artifact back into `install_path` atomically.
pub fn restore_backup_artifact(
    backup_path: &Path,
    install_path: &Path,
    is_directory: bool,
) -> Result<(), UpdateError> {
    if is_directory {
        if !backup_path.is_dir() {
            return Err(UpdateError::Install(format!(
                "rollback backup directory is missing: {}",
                backup_path.display()
            )));
        }
    } else if !backup_path.is_file() {
        return Err(UpdateError::Install(format!(
            "rollback backup file is missing: {}",
            backup_path.display()
        )));
    }

    let parent = install_path
        .parent()
        .ok_or_else(|| UpdateError::Install("install_path has no parent directory".into()))?;
    std::fs::create_dir_all(parent).map_err(|err| UpdateError::Io(err.to_string()))?;

    let base_name = install_path
        .file_name()
        .map_or_else(|| "pawsh".to_string(), |n| n.to_string_lossy().into_owned());
    let staged = parent.join(format!("{base_name}.rollback-stage.{}", std::process::id()));
    let broken = parent.join(format!(
        "{base_name}.rollback-failed.{}",
        std::process::id()
    ));

    remove_path_if_exists(&staged);
    remove_path_if_exists(&broken);

    let stage_res = if is_directory {
        copy_dir_recursive(backup_path, &staged, 0)
    } else {
        copy_file_preserving_mode(backup_path, &staged)
    };
    if let Err(err) = stage_res {
        remove_path_if_exists(&staged);
        return Err(err);
    }

    if is_directory {
        // Directory replacement on POSIX cannot overwrite a non-empty target with rename(2),
        // so move the failed bundle aside first, swap in the backup, then remove the failed copy.
        let moved_broken = if install_path.exists() {
            std::fs::rename(install_path, &broken).map_err(|err| {
                remove_path_if_exists(&staged);
                UpdateError::Install(format!("failed to move broken bundle aside: {err}"))
            })?;
            true
        } else {
            false
        };

        if let Err(err) = std::fs::rename(&staged, install_path) {
            if moved_broken {
                let _ = std::fs::rename(&broken, install_path);
            }
            remove_path_if_exists(&staged);
            return Err(UpdateError::Install(format!(
                "failed to restore backup bundle: {err}"
            )));
        }
        if moved_broken {
            remove_path_if_exists(&broken);
        }
    } else {
        // On Windows, replacing a running executable requires moving the running file aside first.
        #[cfg(target_os = "windows")]
        {
            let moved_broken = if install_path.exists() {
                std::fs::rename(install_path, &broken).map_err(|err| {
                    remove_path_if_exists(&staged);
                    UpdateError::Install(format!("failed to move broken executable aside: {err}"))
                })?;
                true
            } else {
                false
            };
            if let Err(err) = std::fs::rename(&staged, install_path) {
                if moved_broken {
                    let _ = std::fs::rename(&broken, install_path);
                }
                remove_path_if_exists(&staged);
                return Err(UpdateError::Install(format!(
                    "failed to restore backup executable: {err}"
                )));
            }
            // Best-effort cleanup; if locked by current Windows process, next startup removes it.
            let _ = std::fs::remove_file(&broken);
        }
        #[cfg(not(target_os = "windows"))]
        {
            if let Err(err) = std::fs::rename(&staged, install_path) {
                remove_path_if_exists(&staged);
                return Err(UpdateError::Install(format!(
                    "failed to atomically restore backup binary: {err}"
                )));
            }
        }
    }

    Ok(())
}

/// Deletes the preserved backup artifact and its empty version slot directory.
pub fn cleanup_backup_artifact(backup_path: &Path, updates_dir: &Path) {
    remove_path_if_exists(backup_path);
    let root = rollback_backup_root(updates_dir);
    if let Some(slot) = backup_path.parent()
        && slot.starts_with(&root)
        && slot != root
    {
        let _ = std::fs::remove_dir(slot);
    }
}

/// Evaluates `pending-update.json` at application startup, advancing the state machine
/// deterministically and performing automatic rollback when a newly installed version failed to
/// reach healthy status on its previous launch.
pub fn evaluate_startup_health(
    updates_dir: &Path,
    current_version: &str,
    now_utc: u64,
) -> StartupHealthOutcome {
    let sentinel = match read_pending_update_sentinel(updates_dir) {
        Ok(None) => return StartupHealthOutcome::NoPendingUpdate,
        Ok(Some(s)) => s,
        Err(reason) => {
            tracing::warn!(%reason, "removing corrupt pending-update.json sentinel");
            let _ = std::fs::remove_file(pending_update_path(updates_dir));
            return StartupHealthOutcome::RecoveredCorruptSentinel { reason };
        }
    };

    // Case 1: External helper (or manual intervention) already restored the previous version,
    // leaving a stale sentinel behind. Clean up and ensure the user still sees a rollback notice.
    if current_version == sentinel.previous_version && sentinel.attempt_count > 0 {
        let _ = std::fs::remove_file(pending_update_path(updates_dir));
        cleanup_backup_artifact(&sentinel.backup_path, updates_dir);
        let notice = load_rollback_notice(updates_dir).unwrap_or_else(|| {
            let n = RollbackNotice::new(
                sentinel.target_version.clone(),
                sentinel.previous_version.clone(),
                RollbackReason::EarlyExit,
                now_utc,
            );
            let _ = write_rollback_notice(updates_dir, &n);
            n
        });
        return StartupHealthOutcome::RolledBack {
            notice,
            relaunch_path: None,
        };
    }

    // Case 2: Running a completely unrelated version (e.g. user manually installed another release).
    if current_version != sentinel.target_version {
        tracing::info!(
            current = %current_version,
            expected_target = %sentinel.target_version,
            "clearing stale pending-update sentinel for different version"
        );
        let _ = std::fs::remove_file(pending_update_path(updates_dir));
        cleanup_backup_artifact(&sentinel.backup_path, updates_dir);
        return StartupHealthOutcome::NoPendingUpdate;
    }

    // Case 3: Previous attempt of `target_version` never confirmed healthy -> automatic rollback!
    if sentinel.attempt_count >= sentinel.effective_max_attempts() {
        let reason = if sentinel.attempt_count > 1 {
            RollbackReason::MaxAttemptsExceeded
        } else {
            RollbackReason::StartupCrash
        };
        tracing::error!(
            failed_version = %sentinel.target_version,
            restored_version = %sentinel.previous_version,
            attempts = sentinel.attempt_count,
            "updated version failed health confirmation; triggering automatic rollback"
        );

        // Always remove sentinel BEFORE/REGARDLESS OF restore result so rollback can NEVER loop!
        let _ = std::fs::remove_file(pending_update_path(updates_dir));

        match restore_backup_artifact(
            &sentinel.backup_path,
            &sentinel.install_path,
            sentinel.is_directory,
        ) {
            Ok(()) => {
                cleanup_backup_artifact(&sentinel.backup_path, updates_dir);
                let notice = RollbackNotice::new(
                    sentinel.target_version,
                    sentinel.previous_version,
                    reason,
                    now_utc,
                );
                if let Err(err) = write_rollback_notice(updates_dir, &notice) {
                    tracing::warn!(%err, "failed to persist rollback-notice.json");
                }
                return StartupHealthOutcome::RolledBack {
                    notice,
                    relaunch_path: Some(sentinel.install_path),
                };
            }
            Err(err) => {
                tracing::error!(
                    %err,
                    backup = %sentinel.backup_path.display(),
                    "automatic rollback could not restore backup; cleared sentinel to prevent loop"
                );
                cleanup_backup_artifact(&sentinel.backup_path, updates_dir);
                return StartupHealthOutcome::RecoveredCorruptSentinel {
                    reason: format!("rollback backup unavailable: {err}"),
                };
            }
        }
    }

    // Case 4: Within allowed attempts (`attempt_count < max_attempts`). Increment attempt counter
    // atomically right now BEFORE full GUI startup so a crash during init is detected next launch!
    let mut updated = sentinel;
    updated.attempt_count = updated.attempt_count.saturating_add(1);
    if let Err(err) = write_pending_update_sentinel(updates_dir, &updated) {
        tracing::warn!(%err, "failed to increment pending-update attempt_count");
    }
    let window = updated.clamped_health_window();
    StartupHealthOutcome::PendingConfirmation {
        sentinel: updated,
        window,
    }
}

/// Confirms that the newly updated version started cleanly and survived its stability window.
///
/// Clears `pending-update.json` and deletes the now-unneeded rollback backup.
/// Returns `Ok(true)` if a pending update was confirmed and cleaned up, `Ok(false)` if none existed.
pub fn mark_startup_healthy(updates_dir: &Path) -> Result<bool, UpdateError> {
    let path = pending_update_path(updates_dir);
    let sentinel = match read_pending_update_sentinel(updates_dir) {
        Ok(Some(s)) => s,
        Ok(None) => return Ok(false),
        Err(reason) => {
            tracing::warn!(%reason, "clearing unreadable pending-update sentinel on healthy mark");
            let _ = std::fs::remove_file(&path);
            return Ok(true);
        }
    };

    if path.exists() {
        std::fs::remove_file(&path).map_err(|err| UpdateError::Io(err.to_string()))?;
    }
    cleanup_backup_artifact(&sentinel.backup_path, updates_dir);
    tracing::info!(
        version = %sentinel.target_version,
        previous = %sentinel.previous_version,
        "post-update health check passed; cleared sentinel and rollback backup"
    );
    Ok(true)
}

/// Cleans orphaned rollback backup slots ONLY when no `pending-update.json` sentinel is active.
pub fn cleanup_orphaned_rollback_backups(updates_dir: &Path) {
    if has_pending_update_sentinel(updates_dir) {
        return;
    }
    let root = rollback_backup_root(updates_dir);
    if root.is_dir() {
        let _ = std::fs::remove_dir_all(&root);
    }
}

fn remove_path_if_exists(path: &Path) {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_dir() {
            let _ = std::fs::remove_dir_all(path);
        } else {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn copy_file_preserving_mode(src: &Path, dst: &Path) -> Result<(), UpdateError> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|err| UpdateError::Io(err.to_string()))?;
    }
    std::fs::copy(src, dst).map_err(|err| {
        UpdateError::Io(format!(
            "failed to copy {} -> {}: {err}",
            src.display(),
            dst.display()
        ))
    })?;
    if let Ok(meta) = std::fs::metadata(src) {
        let _ = std::fs::set_permissions(dst, meta.permissions());
    }
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(dst) {
        let _ = f.sync_all();
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path, depth: usize) -> Result<(), UpdateError> {
    if depth > MAX_BUNDLE_COPY_DEPTH {
        return Err(UpdateError::Install(
            "directory bundle exceeded maximum copy depth".into(),
        ));
    }
    std::fs::create_dir_all(dst).map_err(|err| UpdateError::Io(err.to_string()))?;
    let entries = std::fs::read_dir(src).map_err(|err| UpdateError::Io(err.to_string()))?;
    for entry_res in entries {
        let entry = entry_res.map_err(|err| UpdateError::Io(err.to_string()))?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let file_type = entry
            .file_type()
            .map_err(|err| UpdateError::Io(err.to_string()))?;
        if file_type.is_symlink() {
            #[cfg(unix)]
            {
                let link_target = std::fs::read_link(&src_path)
                    .map_err(|err| UpdateError::Io(err.to_string()))?;
                std::os::unix::fs::symlink(&link_target, &dst_path)
                    .map_err(|err| UpdateError::Io(err.to_string()))?;
            }
            #[cfg(not(unix))]
            {
                copy_file_preserving_mode(&src_path, &dst_path)?;
            }
        } else if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dst_path, depth + 1)?;
        } else {
            copy_file_preserving_mode(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempGuard(PathBuf);

    impl TempGuard {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "pawsh-health-{label}-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn healthy_startup_confirms_clears_sentinel_and_deletes_backup() {
        let tmp = TempGuard::new("healthy");
        let updates_dir = tmp.0.join("updates");
        let install_path = tmp.0.join("bin").join("pawsh");
        std::fs::create_dir_all(install_path.parent().unwrap()).unwrap();
        std::fs::write(&install_path, b"\x7fELF-old-v1.10.0").unwrap();

        let (backup_path, is_dir) =
            backup_install_artifact(&install_path, &updates_dir, "1.10.0").unwrap();
        assert!(!is_dir);
        assert!(backup_path.is_file());

        // Simulate replacing installed binary with v2.0.0 and writing sentinel.
        std::fs::write(&install_path, b"\x7fELF-new-v2.0.0").unwrap();
        let sentinel = PendingUpdateSentinel::new(
            "1.10.0",
            "2.0.0",
            backup_path.clone(),
            install_path.clone(),
            false,
            1_700_000_000,
        );
        write_pending_update_sentinel(&updates_dir, &sentinel).unwrap();

        // First boot of v2.0.0 -> PendingConfirmation with attempt_count incremented to 1.
        let outcome = evaluate_startup_health(&updates_dir, "2.0.0", 1_700_000_005);
        match outcome {
            StartupHealthOutcome::PendingConfirmation {
                sentinel: s,
                window,
            } => {
                assert_eq!(s.attempt_count, 1);
                assert_eq!(window, Duration::from_secs(DEFAULT_HEALTH_WINDOW_SECS));
            }
            other => panic!("expected PendingConfirmation, got {other:?}"),
        }

        // Cleanup while pending MUST NOT erase the rollback backup!
        cleanup_orphaned_rollback_backups(&updates_dir);
        assert!(backup_path.is_file());

        // Workbench survives stability window -> mark_startup_healthy clears sentinel & backup.
        assert!(mark_startup_healthy(&updates_dir).unwrap());
        assert!(!has_pending_update_sentinel(&updates_dir));
        assert!(!backup_path.exists());
        assert_eq!(std::fs::read(&install_path).unwrap(), b"\x7fELF-new-v2.0.0");
        assert!(load_rollback_notice(&updates_dir).is_none());

        // Subsequent launch is normal.
        assert_eq!(
            evaluate_startup_health(&updates_dir, "2.0.0", 1_700_000_100),
            StartupHealthOutcome::NoPendingUpdate
        );
    }

    #[test]
    fn startup_crash_before_healthy_triggers_automatic_rollback_and_notice() {
        let tmp = TempGuard::new("crash-rollback");
        let updates_dir = tmp.0.join("updates");
        let install_path = tmp.0.join("bin").join("pawsh");
        std::fs::create_dir_all(install_path.parent().unwrap()).unwrap();
        std::fs::write(&install_path, b"\x7fELF-working-v1.10.0").unwrap();

        let (backup_path, _) =
            backup_install_artifact(&install_path, &updates_dir, "1.10.0").unwrap();
        std::fs::write(&install_path, b"\x7fELF-broken-v2.0.0").unwrap();

        let sentinel = PendingUpdateSentinel::new(
            "1.10.0",
            "2.0.0",
            backup_path.clone(),
            install_path.clone(),
            false,
            1_700_000_000,
        );
        write_pending_update_sentinel(&updates_dir, &sentinel).unwrap();

        // Launch #1 of v2.0.0 increments attempt_count to 1, then "crashes" (never calls mark_startup_healthy).
        assert!(matches!(
            evaluate_startup_health(&updates_dir, "2.0.0", 1_700_000_002),
            StartupHealthOutcome::PendingConfirmation { .. }
        ));

        // Launch #2 detects attempt_count (1) >= max_attempts (1) -> restores v1.10.0 atomically!
        let outcome = evaluate_startup_health(&updates_dir, "2.0.0", 1_700_000_010);
        match outcome {
            StartupHealthOutcome::RolledBack {
                notice,
                relaunch_path,
            } => {
                assert_eq!(notice.failed_version, "2.0.0");
                assert_eq!(notice.restored_version, "1.10.0");
                assert_eq!(notice.reason, RollbackReason::StartupCrash);
                assert_eq!(relaunch_path.as_deref(), Some(install_path.as_path()));
            }
            other => panic!("expected RolledBack, got {other:?}"),
        }

        // Verify previous binary is restored byte-for-byte, sentinel is cleared (no loop!),
        // and rollback-notice.json is persisted for the UI banner.
        assert_eq!(
            std::fs::read(&install_path).unwrap(),
            b"\x7fELF-working-v1.10.0"
        );
        assert!(!has_pending_update_sentinel(&updates_dir));
        assert!(!backup_path.exists());

        let persisted_notice = load_rollback_notice(&updates_dir).expect("notice persisted");
        assert_eq!(persisted_notice.failed_version, "2.0.0");
        assert_eq!(persisted_notice.restored_version, "1.10.0");

        // Next launch sees NoPendingUpdate (never loops!) and keeps notice until dismissed.
        assert_eq!(
            evaluate_startup_health(&updates_dir, "1.10.0", 1_700_000_020),
            StartupHealthOutcome::NoPendingUpdate
        );
        clear_rollback_notice(&updates_dir);
        assert!(load_rollback_notice(&updates_dir).is_none());
    }

    #[test]
    fn directory_bundle_backup_and_rollback_restore_recursively() {
        let tmp = TempGuard::new("bundle-rollback");
        let updates_dir = tmp.0.join("updates");
        let bundle = tmp.0.join("Pawsh.app");
        let exe_dir = bundle.join("Contents").join("MacOS");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::write(exe_dir.join("pawsh"), b"old-macho-binary").unwrap();
        std::fs::write(
            bundle.join("Contents").join("Info.plist"),
            b"<plist>1.10.0</plist>",
        )
        .unwrap();

        let (backup_path, is_dir) =
            backup_install_artifact(&bundle, &updates_dir, "1.10.0").unwrap();
        assert!(is_dir);
        assert!(backup_path.is_dir());

        // Overwrite bundle with broken version.
        std::fs::write(exe_dir.join("pawsh"), b"broken-v2-binary").unwrap();
        std::fs::write(
            bundle.join("Contents").join("Info.plist"),
            b"<plist>2.0.0</plist>",
        )
        .unwrap();

        restore_backup_artifact(&backup_path, &bundle, true).unwrap();
        assert_eq!(
            std::fs::read(exe_dir.join("pawsh")).unwrap(),
            b"old-macho-binary"
        );
        assert_eq!(
            std::fs::read(bundle.join("Contents").join("Info.plist")).unwrap(),
            b"<plist>1.10.0</plist>"
        );
    }

    #[test]
    fn corrupt_sentinel_and_missing_backup_recover_without_infinite_loop() {
        let tmp = TempGuard::new("corrupt-loop-guard");
        let updates_dir = tmp.0.join("updates");
        std::fs::create_dir_all(&updates_dir).unwrap();

        // 1. Corrupt JSON sentinel -> removed and recovered cleanly.
        std::fs::write(pending_update_path(&updates_dir), b"{not-valid-json").unwrap();
        assert!(matches!(
            evaluate_startup_health(&updates_dir, "2.0.0", 1_700_000_000),
            StartupHealthOutcome::RecoveredCorruptSentinel { .. }
        ));
        assert!(!has_pending_update_sentinel(&updates_dir));

        // 2. Missing backup on retry -> sentinel cleared so it can never loop infinitely.
        let mut sentinel = PendingUpdateSentinel::new(
            "1.10.0",
            "2.0.0",
            updates_dir.join("rollback-backup/v1.10.0/missing-pawsh"),
            tmp.0.join("pawsh"),
            false,
            1_700_000_000,
        );
        sentinel.attempt_count = 1;
        write_pending_update_sentinel(&updates_dir, &sentinel).unwrap();
        assert!(matches!(
            evaluate_startup_health(&updates_dir, "2.0.0", 1_700_000_010),
            StartupHealthOutcome::RecoveredCorruptSentinel { .. }
        ));
        assert!(!has_pending_update_sentinel(&updates_dir));
        assert_eq!(
            evaluate_startup_health(&updates_dir, "2.0.0", 1_700_000_020),
            StartupHealthOutcome::NoPendingUpdate
        );
    }
}
