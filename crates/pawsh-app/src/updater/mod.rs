//! Cross-platform GitHub Releases auto-updater coordinator for Pawsh Core.
//!
//! Operates strictly off the GPUI UI thread on the shared Tokio runtime, enforces mandatory
//! SHA-256 verification and HTTPS-only trusted hosts, and supports both full builds and
//! pure Core (`--no-default-features` / `--no-plugins`) mode.

pub mod github;
pub mod health;
pub mod linux;
pub mod platform;

pub use github::{
    CURRENT_APP_VERSION, DEFAULT_GITHUB_REPO, ReleaseAsset, ReleaseInfo, UpdateEndpoint,
    UpdateError, is_newer_version, parse_semver,
};
pub use health::{
    DEFAULT_HEALTH_WINDOW_SECS, DEFAULT_MAX_ATTEMPTS, PendingUpdateSentinel, RollbackNotice,
    RollbackReason, StartupHealthOutcome, clear_rollback_notice, evaluate_startup_health,
    load_rollback_notice, mark_startup_healthy,
};
pub use linux::{
    LinuxInstallKind, LinuxInstallProbe, PackageManagerUpdateNotice,
    detect_linux_install_kind_from_env, package_manager_update_notice,
};
pub use platform::{
    ApplyOutcome, InstallKind, RuntimePlatform, format_bytes, format_epoch_utc,
    is_auto_updater_enabled, is_current_platform_auto_updater_supported, select_best_asset,
};

use github::{build_http_client, fetch_latest_release};
use parking_lot::RwLock;
use pawsh_config::UpdateSettings;
use platform::{
    apply_prepared_update, cleanup_stale_update_artifacts, detect_current_install_kind,
    download_and_verify_asset, open_external_url, reveal_file_in_manager,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::{Notify, oneshot, watch};

const STARTUP_GRACE_SECS: u64 = 4;
const IDLE_CHECK_POLL_SECS: u64 = 30 * 60;

/// Extra manual-installation guidance when in-place restart is not possible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManualInstallNotice {
    pub message: String,
    pub file_path: PathBuf,
    pub install_command: Option<String>,
}

/// Verified downloaded release package staged and ready for installation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedUpdate {
    pub release: ReleaseInfo,
    pub asset: ReleaseAsset,
    pub downloaded_path: PathBuf,
    pub install_kind: InstallKind,
    pub sha256_verified: bool,
    pub manual_notice: Option<ManualInstallNotice>,
}

/// Current state machine snapshot for the auto-updater UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate {
        checked_at_epoch: u64,
        latest_version: Option<String>,
    },
    Available(Box<ReleaseInfo>),
    Downloading {
        release: Box<ReleaseInfo>,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    ReadyToInstall(Box<PreparedUpdate>),
    Installing {
        version: String,
    },
    Error {
        message: String,
        release_url: String,
    },
}

/// Immutable read-only snapshot rendered by Preferences -> About, Titlebar, Banner, and Toast UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateSnapshot {
    pub current_version: String,
    pub platform: RuntimePlatform,
    pub install_kind: InstallKind,
    pub repo: String,
    pub releases_url: String,
    pub status: UpdateStatus,
    pub banner_dismissed_version: Option<String>,
    pub rollback_notice: Option<RollbackNotice>,
}

impl UpdateSnapshot {
    /// Returns `true` when the built-in auto-updater UI and actions are enabled for this build/install.
    #[inline]
    pub fn is_auto_updater_enabled(&self) -> bool {
        is_auto_updater_enabled(self.platform, self.install_kind)
    }

    /// Returns the newly available release if it has not been skipped by user settings.
    pub fn visible_available_release(&self, settings: &UpdateSettings) -> Option<&ReleaseInfo> {
        if !self.is_auto_updater_enabled() {
            return None;
        }
        match &self.status {
            UpdateStatus::Available(release) if !settings.is_version_skipped(&release.version) => {
                Some(release.as_ref())
            }
            _ => None,
        }
    }

    /// Returns the release to show in the non-blocking top-right toast notification.
    pub fn should_show_toast(&self, settings: &UpdateSettings) -> Option<&ReleaseInfo> {
        let release = self.visible_available_release(settings)?;
        if self
            .banner_dismissed_version
            .as_deref()
            .is_some_and(|v| v.eq_ignore_ascii_case(&release.version))
        {
            return None;
        }
        Some(release)
    }
}

struct UpdateInner {
    settings: UpdateSettings,
    status: UpdateStatus,
    banner_dismissed_version: Option<String>,
    rollback_notice: Option<RollbackNotice>,
    pending_health_window: Option<Duration>,
    health_confirmed: bool,
    pending_last_checked: Option<u64>,
    in_flight_check: bool,
    in_flight_download: bool,
    in_flight_install: bool,
    revision: u64,
}

/// Shared process-wide auto-updater coordinator.
pub struct UpdateManager {
    runtime: Arc<Runtime>,
    updates_dir: PathBuf,
    endpoint: UpdateEndpoint,
    platform: RuntimePlatform,
    install_kind: InstallKind,
    current_version: String,
    no_auto_check: bool,
    inner: RwLock<UpdateInner>,
    rev_tx: watch::Sender<u64>,
    schedule_notify: Arc<Notify>,
    cancel_download: Arc<AtomicBool>,
    workbench_ready: AtomicBool,
}

impl std::fmt::Debug for UpdateManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.inner.read();
        f.debug_struct("UpdateManager")
            .field("current_version", &self.current_version)
            .field("platform", &self.platform)
            .field("install_kind", &self.install_kind)
            .field("repo", &self.endpoint.repo)
            .field("revision", &inner.revision)
            .finish_non_exhaustive()
    }
}

impl UpdateManager {
    /// Creates a new [`UpdateManager`] backed by the official GitHub Releases endpoint.
    pub fn new(
        runtime: Arc<Runtime>,
        config_root: &Path,
        settings: &UpdateSettings,
        no_auto_check: bool,
    ) -> Arc<Self> {
        Self::with_endpoint(
            runtime,
            config_root,
            settings,
            UpdateEndpoint::default_github(),
            RuntimePlatform::current(),
            detect_current_install_kind(),
            CURRENT_APP_VERSION.to_string(),
            no_auto_check,
        )
    }

    /// Creates an [`UpdateManager`] with explicit endpoint/platform parameters (useful for tests).
    #[allow(
        clippy::too_many_arguments,
        reason = "constructor accepts explicit runtime, endpoint, platform, and install parameters for testing"
    )]
    pub fn with_endpoint(
        runtime: Arc<Runtime>,
        config_root: &Path,
        settings: &UpdateSettings,
        endpoint: UpdateEndpoint,
        platform: RuntimePlatform,
        install_kind: InstallKind,
        current_version: String,
        no_auto_check: bool,
    ) -> Arc<Self> {
        let (rev_tx, _rx) = watch::channel(1u64);
        Arc::new(Self {
            runtime,
            updates_dir: config_root.join("updates"),
            endpoint,
            platform,
            install_kind,
            current_version,
            no_auto_check: no_auto_check || !is_auto_updater_enabled(platform, install_kind),
            inner: RwLock::new(UpdateInner {
                settings: settings.clamped(),
                status: UpdateStatus::Idle,
                banner_dismissed_version: None,
                rollback_notice: None,
                pending_health_window: None,
                health_confirmed: false,
                pending_last_checked: None,
                in_flight_check: false,
                in_flight_download: false,
                in_flight_install: false,
                revision: 1,
            }),
            rev_tx,
            schedule_notify: Arc::new(Notify::new()),
            cancel_download: Arc::new(AtomicBool::new(false)),
            workbench_ready: AtomicBool::new(false),
        })
    }

    /// Evaluates any `pending-update.json` sentinel on startup and loads any unread
    /// `rollback-notice.json` marker so the workbench can display a bilingual rollback banner.
    ///
    /// Runs synchronously during early process bootstrap (before opening windows) so a failed
    /// update can restore the previous binary before user data or UI state is touched.
    pub fn evaluate_startup_health_on_boot(&self) -> StartupHealthOutcome {
        let outcome =
            evaluate_startup_health(&self.updates_dir, &self.current_version, now_epoch_secs());
        let notice = match &outcome {
            StartupHealthOutcome::RolledBack { notice, .. } => Some(notice.clone()),
            _ => load_rollback_notice(&self.updates_dir),
        };
        let window = match &outcome {
            StartupHealthOutcome::PendingConfirmation { window, .. } => Some(*window),
            _ => None,
        };
        let mut inner = self.inner.write();
        inner.rollback_notice = notice;
        inner.pending_health_window = window;
        if inner.rollback_notice.is_some() {
            self.bump_revision_locked(&mut inner);
        }
        outcome
    }

    /// Signals that the primary workbench window initialized cleanly, arming the non-blocking
    /// post-update stability timer to clear `pending-update.json` and the rollback backup.
    pub fn notify_workbench_ready(self: &Arc<Self>) {
        if self.workbench_ready.swap(true, Ordering::AcqRel) {
            return;
        }
        let window = self.inner.read().pending_health_window;
        let Some(wait_dur) = window else {
            return;
        };
        let mgr = Arc::clone(self);
        self.runtime.spawn(async move {
            tokio::time::sleep(wait_dur).await;
            let updates_dir = mgr.updates_dir.clone();
            let res = tokio::task::spawn_blocking(move || mark_startup_healthy(&updates_dir)).await;
            if let Ok(Ok(true)) = res {
                let mut inner = mgr.inner.write();
                inner.pending_health_window = None;
                inner.health_confirmed = true;
            }
        });
    }

    /// Confirms health during an orderly user-initiated shutdown if the workbench already mounted
    /// cleanly (preventing quick intentional exits from falsely triggering a rollback).
    pub fn mark_clean_shutdown_healthy(&self) {
        if !self.workbench_ready.load(Ordering::Acquire) {
            return;
        }
        let has_pending = {
            let inner = self.inner.read();
            inner.pending_health_window.is_some() && !inner.health_confirmed
        };
        if has_pending && let Ok(true) = mark_startup_healthy(&self.updates_dir) {
            let mut inner = self.inner.write();
            inner.pending_health_window = None;
            inner.health_confirmed = true;
        }
    }

    /// Dismisses the active post-rollback notice banner and deletes `rollback-notice.json`
    /// off the UI thread.
    pub fn dismiss_rollback_notice(&self) {
        let had_notice = {
            let mut inner = self.inner.write();
            let existed = inner.rollback_notice.take().is_some();
            if existed {
                self.bump_revision_locked(&mut inner);
            }
            existed
        };
        if had_notice {
            let updates_dir = self.updates_dir.clone();
            self.runtime.spawn_blocking(move || {
                clear_rollback_notice(&updates_dir);
            });
        }
    }

    /// Returns `true` when the built-in auto-updater is enabled for this platform/installation.
    #[inline]
    pub fn is_enabled(&self) -> bool {
        is_auto_updater_enabled(self.platform, self.install_kind)
    }

    /// Starts stale-artifact cleanup and the low-power background update check scheduler.
    pub fn start_background_scheduler(self: &Arc<Self>) {
        tracing::info!(
            enabled = self.is_enabled(),
            auto_check = !self.no_auto_check,
            version = %self.current_version,
            platform = ?self.platform,
            install_kind = ?self.install_kind,
            "updater initialized"
        );
        if !self.is_enabled() {
            return;
        }

        let updates_dir = self.updates_dir.clone();
        self.runtime.spawn_blocking(move || {
            cleanup_stale_update_artifacts(&updates_dir);
        });

        if self.no_auto_check {
            return;
        }

        let mgr = Arc::clone(self);
        self.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_secs(STARTUP_GRACE_SECS)).await;

            loop {
                let settings = mgr.inner.read().settings.clone();
                let now = now_epoch_secs();
                if settings.is_check_due(now) {
                    mgr.check_now(false);
                }

                let sleep_dur = if settings.auto_check {
                    match settings.last_checked_epoch_secs {
                        None => Duration::from_secs(IDLE_CHECK_POLL_SECS),
                        Some(last) => {
                            let interval_secs = u64::from(settings.check_interval_hours.clamp(
                                UpdateSettings::MIN_CHECK_INTERVAL_HOURS,
                                UpdateSettings::MAX_CHECK_INTERVAL_HOURS,
                            )) * 3600;
                            let elapsed = now.saturating_sub(last);
                            let remaining = interval_secs.saturating_sub(elapsed).max(60);
                            Duration::from_secs(remaining.min(IDLE_CHECK_POLL_SECS))
                        }
                    }
                } else {
                    Duration::from_secs(IDLE_CHECK_POLL_SECS)
                };

                tokio::select! {
                    () = tokio::time::sleep(sleep_dur) => {}
                    () = mgr.schedule_notify.notified() => {}
                }
            }
        });
    }

    /// Returns a cloned snapshot of the current update state.
    pub fn snapshot(&self) -> UpdateSnapshot {
        let inner = self.inner.read();
        UpdateSnapshot {
            current_version: self.current_version.clone(),
            platform: self.platform,
            install_kind: self.install_kind,
            repo: self.endpoint.repo.clone(),
            releases_url: self.endpoint.releases_page_url(),
            status: inner.status.clone(),
            banner_dismissed_version: inner.banner_dismissed_version.clone(),
            rollback_notice: inner.rollback_notice.clone(),
        }
    }

    /// Subscribes to monotonic state revision notifications whenever the updater transitions.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.rev_tx.subscribe()
    }

    /// Synchronizes persisted update settings and wakes the background scheduler.
    pub fn update_settings(&self, next_settings: &UpdateSettings) {
        if !self.is_enabled() {
            return;
        }
        let sanitized = next_settings.clamped();
        let should_notify = {
            let mut inner = self.inner.write();
            let changed = inner.settings != sanitized;
            let schedule_changed = inner.settings.auto_check != sanitized.auto_check
                || inner.settings.check_interval_hours != sanitized.check_interval_hours
                || inner.settings.channel != sanitized.channel;
            inner.settings = sanitized;
            if changed {
                self.bump_revision_locked(&mut inner);
            }
            schedule_changed
        };
        if should_notify {
            self.schedule_notify.notify_one();
        }
    }

    /// Dismisses the non-blocking top-right toast for `version` during this session.
    pub fn dismiss_banner_for(&self, version: &str) {
        if !self.is_enabled() {
            return;
        }
        let mut inner = self.inner.write();
        inner.banner_dismissed_version = Some(version.to_string());
        self.bump_revision_locked(&mut inner);
    }

    /// Drains the most recent completed check timestamp so the workbench persists it to `config.toml`.
    pub fn take_pending_last_checked(&self) -> Option<u64> {
        self.inner.write().pending_last_checked.take()
    }

    /// Triggers a check against GitHub Releases on the background Tokio runtime.
    ///
    /// Silent background checks (`manual == false`) suppress transient network/rate-limit errors
    /// so offline users are never bothered.
    pub fn check_now(self: &Arc<Self>, manual: bool) {
        if !self.is_enabled() {
            return;
        }
        let channel = {
            let mut inner = self.inner.write();
            if inner.in_flight_check || inner.in_flight_download || inner.in_flight_install {
                return;
            }
            inner.in_flight_check = true;
            if manual || !matches!(inner.status, UpdateStatus::Available(_)) {
                inner.status = UpdateStatus::Checking;
                self.bump_revision_locked(&mut inner);
            }
            inner.settings.channel
        };

        let mgr = Arc::clone(self);
        tracing::info!(
            manual,
            ?channel,
            current = %self.current_version,
            "checking for Pawsh updates"
        );
        self.runtime.spawn(async move {
            let client = match build_http_client(20, mgr.endpoint.allowed_custom_host.clone()) {
                Ok(c) => c,
                Err(err) => {
                    mgr.finish_check_error(manual, err.to_string());
                    return;
                }
            };

            match fetch_latest_release(&client, &mgr.endpoint, channel, &mgr.current_version).await
            {
                Ok(Some(release)) => {
                    let checked_at = now_epoch_secs();
                    let newer =
                        is_newer_version(&mgr.current_version, &release.version).unwrap_or(false);
                    tracing::info!(
                        latest = %release.version,
                        current = %mgr.current_version,
                        newer,
                        "update check completed"
                    );
                    let mut inner = mgr.inner.write();
                    inner.in_flight_check = false;
                    inner.settings.last_checked_epoch_secs = Some(checked_at);
                    inner.pending_last_checked = Some(checked_at);
                    if newer {
                        let skipped = inner.settings.is_version_skipped(&release.version);
                        if !manual && skipped {
                            inner.status = UpdateStatus::UpToDate {
                                checked_at_epoch: checked_at,
                                latest_version: Some(release.version),
                            };
                        } else {
                            inner.status = UpdateStatus::Available(Box::new(release));
                        }
                    } else {
                        inner.status = UpdateStatus::UpToDate {
                            checked_at_epoch: checked_at,
                            latest_version: Some(release.version),
                        };
                    }
                    mgr.bump_revision_locked(&mut inner);
                }
                Ok(None) => {
                    tracing::info!(current = %mgr.current_version, "update check completed: no newer release found");
                    let checked_at = now_epoch_secs();
                    let mut inner = mgr.inner.write();
                    inner.in_flight_check = false;
                    inner.settings.last_checked_epoch_secs = Some(checked_at);
                    inner.pending_last_checked = Some(checked_at);
                    inner.status = UpdateStatus::UpToDate {
                        checked_at_epoch: checked_at,
                        latest_version: None,
                    };
                    mgr.bump_revision_locked(&mut inner);
                }
                Err(err) => {
                    mgr.finish_check_error(manual, err.to_string());
                }
            }
        });
    }

    fn finish_check_error(&self, manual: bool, message: String) {
        if manual {
            tracing::error!(error = %message, "manual update check failed");
        } else {
            tracing::warn!(error = %message, "background update check failed");
        }
        let mut inner = self.inner.write();
        inner.in_flight_check = false;
        if manual {
            inner.status = UpdateStatus::Error {
                message,
                release_url: self.endpoint.releases_page_url(),
            };
        } else if matches!(inner.status, UpdateStatus::Checking) {
            inner.status = UpdateStatus::Idle;
        }
        self.bump_revision_locked(&mut inner);
    }

    /// Downloads and SHA-256 verifies the best matching asset for the currently available release.
    pub fn start_download(self: &Arc<Self>) {
        if !self.is_enabled() {
            return;
        }
        let release = {
            let mut inner = self.inner.write();
            if inner.in_flight_download || inner.in_flight_install {
                return;
            }
            let UpdateStatus::Available(rel) = &inner.status else {
                return;
            };
            let rel_clone = (**rel).clone();
            inner.in_flight_download = true;
            inner.status = UpdateStatus::Downloading {
                release: Box::new(rel_clone.clone()),
                downloaded_bytes: 0,
                total_bytes: None,
            };
            self.bump_revision_locked(&mut inner);
            rel_clone
        };

        let Some(asset) =
            select_best_asset(&release.assets, self.platform, self.install_kind).cloned()
        else {
            tracing::error!(
                version = %release.version,
                platform = ?self.platform,
                install_kind = ?self.install_kind,
                "no compatible update asset found for platform"
            );
            let mut inner = self.inner.write();
            inner.in_flight_download = false;
            inner.status = UpdateStatus::Error {
                message: UpdateError::AssetNotFound.to_string(),
                release_url: release.release_url,
            };
            self.bump_revision_locked(&mut inner);
            return;
        };

        tracing::info!(
            version = %release.version,
            filename = %asset.filename,
            expected_bytes = asset.size,
            "starting update package download"
        );
        self.cancel_download.store(false, Ordering::Relaxed);
        let mgr = Arc::clone(self);
        let staging_dir = self.updates_dir.join("staging").join(&release.version);
        let cancel_flag = Arc::clone(&self.cancel_download);

        self.runtime.spawn(async move {
            let client = match build_http_client(600, mgr.endpoint.allowed_custom_host.clone()) {
                Ok(c) => c,
                Err(err) => {
                    let mut inner = mgr.inner.write();
                    inner.in_flight_download = false;
                    inner.status = UpdateStatus::Error {
                        message: err.to_string(),
                        release_url: release.release_url,
                    };
                    mgr.bump_revision_locked(&mut inner);
                    return;
                }
            };

            let progress_mgr = Arc::clone(&mgr);
            let progress_rel = release.clone();
            let dl_res = download_and_verify_asset(
                &client,
                &asset,
                mgr.endpoint.allowed_custom_host.as_deref(),
                &staging_dir,
                &cancel_flag,
                move |downloaded_bytes, total_bytes| {
                    let mut inner = progress_mgr.inner.write();
                    if matches!(inner.status, UpdateStatus::Downloading { .. }) {
                        inner.status = UpdateStatus::Downloading {
                            release: Box::new(progress_rel.clone()),
                            downloaded_bytes,
                            total_bytes,
                        };
                        progress_mgr.bump_revision_locked(&mut inner);
                    }
                },
            )
            .await;

            let mut inner = mgr.inner.write();
            inner.in_flight_download = false;
            match dl_res {
                Ok(downloaded_path) => {
                    tracing::info!(
                        version = %release.version,
                        filename = %asset.filename,
                        path = %downloaded_path.display(),
                        "update package downloaded and SHA-256 verified"
                    );
                    inner.status = UpdateStatus::ReadyToInstall(Box::new(PreparedUpdate {
                        release,
                        asset,
                        downloaded_path,
                        install_kind: mgr.install_kind,
                        sha256_verified: true,
                        manual_notice: None,
                    }));
                }
                Err(UpdateError::Cancelled) => {
                    tracing::info!(version = %release.version, "update download cancelled by user");
                    inner.status = UpdateStatus::Available(Box::new(release));
                }
                Err(err) => {
                    tracing::error!(version = %release.version, %err, "update download or verification failed");
                    inner.status = UpdateStatus::Error {
                        message: err.to_string(),
                        release_url: release.release_url,
                    };
                }
            }
            mgr.bump_revision_locked(&mut inner);
        });
    }

    /// Requests cancellation of any in-flight update download.
    pub fn cancel_download(&self) {
        tracing::info!("requesting update download cancellation");
        self.cancel_download.store(true, Ordering::Relaxed);
    }

    /// Applies the currently staged, SHA-256 verified update on a blocking worker thread.
    pub fn install_ready_update(
        self: &Arc<Self>,
    ) -> oneshot::Receiver<Result<ApplyOutcome, String>> {
        let (tx, rx) = oneshot::channel();
        if !self.is_enabled() {
            let _ = tx.send(Err(UpdateError::Disabled.to_string()));
            return rx;
        }
        let prepared = {
            let mut inner = self.inner.write();
            if inner.in_flight_install {
                let _ = tx.send(Err("an update installation is already in progress".into()));
                return rx;
            }
            let UpdateStatus::ReadyToInstall(prep) = &inner.status else {
                let _ = tx.send(Err("no verified update is ready to install".into()));
                return rx;
            };
            let cloned = (**prep).clone();
            inner.in_flight_install = true;
            inner.status = UpdateStatus::Installing {
                version: cloned.release.version.clone(),
            };
            self.bump_revision_locked(&mut inner);
            cloned
        };

        let mgr = Arc::clone(self);
        tracing::info!(
            version = %prepared.release.version,
            install_kind = ?prepared.install_kind,
            path = %prepared.downloaded_path.display(),
            "installing verified Pawsh update"
        );
        self.runtime.spawn_blocking(move || {
            let outcome = apply_prepared_update(&prepared, &mgr.updates_dir, &mgr.current_version);
            let mut inner = mgr.inner.write();
            inner.in_flight_install = false;
            match outcome {
                Ok(ApplyOutcome::RestartRequired) => {
                    tracing::info!(
                        version = %prepared.release.version,
                        "update staged; restart required"
                    );
                    mgr.bump_revision_locked(&mut inner);
                    let _ = tx.send(Ok(ApplyOutcome::RestartRequired));
                }
                Ok(ApplyOutcome::ManualActionRequired {
                    message,
                    file_path,
                    install_command,
                }) => {
                    tracing::info!(
                        version = %prepared.release.version,
                        file = %file_path.display(),
                        "update requires manual installation step"
                    );
                    let mut updated = prepared;
                    updated.manual_notice = Some(ManualInstallNotice {
                        message: message.clone(),
                        file_path: file_path.clone(),
                        install_command: install_command.clone(),
                    });
                    inner.status = UpdateStatus::ReadyToInstall(Box::new(updated));
                    mgr.bump_revision_locked(&mut inner);
                    let _ = tx.send(Ok(ApplyOutcome::ManualActionRequired {
                        message,
                        file_path,
                        install_command,
                    }));
                }
                Err(err) => {
                    let msg = err.to_string();
                    tracing::error!(
                        version = %prepared.release.version,
                        error = %msg,
                        "update installation failed"
                    );
                    inner.status = UpdateStatus::Error {
                        message: msg.clone(),
                        release_url: prepared.release.release_url,
                    };
                    mgr.bump_revision_locked(&mut inner);
                    let _ = tx.send(Err(msg));
                }
            }
        });

        rx
    }

    /// Opens a validated HTTPS release URL in the system browser.
    pub fn open_release_url(&self, url: &str) {
        let target = if url.trim().is_empty() {
            self.endpoint.releases_page_url()
        } else {
            url.trim().to_string()
        };
        open_external_url(&target);
    }

    /// Reveals a downloaded package file in the OS file manager.
    pub fn reveal_file(path: &Path) {
        reveal_file_in_manager(path);
    }

    fn bump_revision_locked(&self, inner: &mut UpdateInner) {
        inner.revision = inner.revision.saturating_add(1);
        let _ = self.rev_tx.send(inner.revision);
    }
}

fn now_epoch_secs() -> u64 {
    pawsh_core::unix_epoch_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn sha256_hex(data: &[u8]) -> String {
        hex::encode(Sha256::digest(data))
    }

    #[test]
    fn update_manager_end_to_end_check_download_and_verify() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap(),
        );
        let payload = b"MZpawsh-e2e-installer-bytes-0123456789".to_vec();
        let digest = sha256_hex(&payload);
        let platform = RuntimePlatform {
            os: "windows",
            arch: "x86_64",
            target: "x86_64-pc-windows-msvc",
        };
        let filename = "Pawsh-0.2.0-windows-x86_64-setup.exe";

        let (base, server) = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let base = format!("http://127.0.0.1:{}", addr.port());
            let manifest = serde_json::json!({
                "schemaVersion": 1,
                "name": "Pawsh",
                "version": "0.2.0",
                "tag": "v0.2.0",
                "prerelease": false,
                "publishedAt": "2026-12-20T10:00:00Z",
                "releaseUrl": format!("{base}/releases/tag/v0.2.0"),
                "checksumsUrl": format!("{base}/download/SHA256SUMS.txt"),
                "assets": [
                    {
                        "os": platform.os,
                        "arch": platform.arch,
                        "target": platform.target,
                        "format": "exe",
                        "filename": filename,
                        "primary": true,
                        "size": payload.len(),
                        "sha256": digest,
                        "url": format!("{base}/download/{filename}"),
                    }
                ]
            })
            .to_string();

            let payload_c = payload.clone();
            let srv = tokio::spawn(async move {
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else {
                        break;
                    };
                    let m = manifest.clone();
                    let p = payload_c.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let Ok(n) = sock.read(&mut buf).await else {
                            return;
                        };
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        if path == "/releases/latest/download/release-manifest.json" {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                m.len()
                            );
                            let _ = sock.write_all(hdr.as_bytes()).await;
                            let _ = sock.write_all(m.as_bytes()).await;
                        } else if path == "/download/Pawsh-0.2.0-windows-x86_64-setup.exe" {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                p.len()
                            );
                            let _ = sock.write_all(hdr.as_bytes()).await;
                            let _ = sock.write_all(&p).await;
                        } else {
                            let _ = sock
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                        }
                    });
                }
            });
            (base, srv)
        });

        let dir = std::env::temp_dir().join(format!("pawsh-upd-mgr-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mgr = UpdateManager::with_endpoint(
            Arc::clone(&rt),
            &dir,
            &UpdateSettings::default(),
            UpdateEndpoint::for_local_server(&base),
            platform,
            InstallKind::WindowsInstaller,
            "0.1.0".to_string(),
            true,
        );
        let mut rx = mgr.subscribe();

        mgr.check_now(true);
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let UpdateStatus::Available(rel) = &mgr.snapshot().status {
                        assert_eq!(rel.version, "0.2.0");
                        break;
                    }
                    rx.changed().await.unwrap();
                }
            })
            .await
            .expect("timed out waiting for Available status");
        });
        assert!(mgr.take_pending_last_checked().is_some());

        mgr.start_download();
        let prepared = rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    if let UpdateStatus::ReadyToInstall(prep) = mgr.snapshot().status {
                        return *prep;
                    }
                    rx.changed().await.unwrap();
                }
            })
            .await
            .expect("timed out waiting for ReadyToInstall status")
        });

        assert!(prepared.sha256_verified);
        assert_eq!(prepared.asset.filename, filename);
        assert_eq!(std::fs::read(&prepared.downloaded_path).unwrap(), payload);

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_manager_enabled_for_linux_appimage_tarball_and_disabled_for_pkg_managers() {
        use std::sync::atomic::AtomicUsize;

        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap(),
        );
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);

        let (base, server) = rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let base = format!("http://127.0.0.1:{}", addr.port());
            let srv = tokio::spawn(async move {
                loop {
                    let Ok((mut sock, _)) = listener.accept().await else {
                        break;
                    };
                    hits_srv.fetch_add(1, Ordering::SeqCst);
                    let _ = sock
                        .write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        )
                        .await;
                }
            });
            (base, srv)
        });

        let linux_platform = RuntimePlatform {
            os: "linux",
            arch: "x86_64",
            target: "x86_64-unknown-linux-gnu",
        };
        let dir = std::env::temp_dir().join(format!("pawsh-upd-linux-off-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        // AppImage and standalone Tarball have auto-updater ENABLED on Linux!
        for enabled_kind in [InstallKind::LinuxAppImage, InstallKind::LinuxTarball] {
            let mgr = UpdateManager::with_endpoint(
                Arc::clone(&rt),
                &dir,
                &UpdateSettings::default(),
                UpdateEndpoint::for_local_server(&base),
                linux_platform,
                enabled_kind,
                "0.1.0".to_string(),
                true,
            );
            assert!(mgr.is_enabled());
            assert!(mgr.snapshot().is_auto_updater_enabled());
        }

        // Package-managed installs (Flatpak, Deb, Rpm, Aur, Nix) disable auto-updater and never
        // make network requests or self-overwrite.
        for kind in [
            InstallKind::LinuxFlatpak,
            InstallKind::LinuxDeb,
            InstallKind::LinuxRpm,
            InstallKind::LinuxAur,
            InstallKind::LinuxNix,
        ] {
            let mgr = UpdateManager::with_endpoint(
                Arc::clone(&rt),
                &dir,
                &UpdateSettings {
                    auto_check: true,
                    ..UpdateSettings::default()
                },
                UpdateEndpoint::for_local_server(&base),
                linux_platform,
                kind,
                "0.1.0".to_string(),
                false,
            );
            assert!(!mgr.is_enabled());
            assert!(!mgr.snapshot().is_auto_updater_enabled());

            mgr.start_background_scheduler();
            mgr.check_now(true);
            mgr.check_now(false);
            mgr.start_download();
            mgr.update_settings(&UpdateSettings::default());
            mgr.dismiss_banner_for("0.2.0");

            let install_res = rt.block_on(mgr.install_ready_update()).unwrap();
            assert_eq!(install_res, Err(UpdateError::Disabled.to_string()));
            assert_eq!(mgr.snapshot().status, UpdateStatus::Idle);
            assert!(mgr.take_pending_last_checked().is_none());
        }

        rt.block_on(async {
            tokio::time::sleep(Duration::from_millis(50)).await;
        });
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        let synthetic_apt_snapshot = UpdateSnapshot {
            current_version: "0.1.0".to_string(),
            platform: linux_platform,
            install_kind: InstallKind::LinuxDeb,
            repo: DEFAULT_GITHUB_REPO.to_string(),
            releases_url: "https://github.com/laolarou726/Pawsh/releases".to_string(),
            status: UpdateStatus::Available(Box::new(ReleaseInfo {
                version: "0.2.0".to_string(),
                tag: "v0.2.0".to_string(),
                prerelease: false,
                published_at: "2026-12-20T10:00:00Z".to_string(),
                release_url: "https://github.com/laolarou726/Pawsh/releases/tag/v0.2.0".into(),
                checksums_url: None,
                notes: None,
                notes_zh_cn: None,
                assets: Vec::new(),
            })),
            banner_dismissed_version: None,
            rollback_notice: None,
        };
        let settings = UpdateSettings::default();
        assert!(
            synthetic_apt_snapshot
                .visible_available_release(&settings)
                .is_none()
        );
        assert!(
            synthetic_apt_snapshot
                .should_show_toast(&settings)
                .is_none()
        );

        server.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
