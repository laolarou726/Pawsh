//! State management, OSC 7 CWD tracking, hover filtering, and non-blocking async SFTP
//! upload orchestration for `pawsh.scp`.

use parking_lot::RwLock;
use pawsh_core::{PaneId, SessionId};
use pawsh_plugin_api::{AsyncRuntimeService, ServiceRegistry};
use pawsh_ssh::{
    SftpClient, SftpError, SftpTransferSummary, SshSessionRegistry, TransferCancelToken,
    TransferProgress,
};
use pawsh_ui::{TextEditOutcome, TextEditState};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Unique identifier for a drag-and-drop SFTP transfer batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScpTransferId(pub u64);

/// Persistent user configuration for `pawsh.scp`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScpConfig {
    pub enabled: bool,
    /// Fallback remote directory used when the terminal has not reported an OSC 7 working directory.
    pub fallback_remote_dir: String,
    /// Auto-dismiss duration for completed pane toast overlays (milliseconds).
    pub auto_dismiss_ms: u64,
    /// Whether to display active SFTP upload progress in the bottom status bar.
    pub show_status_segment: bool,
}

impl Default for ScpConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            fallback_remote_dir: "~".to_string(),
            auto_dismiss_ms: 4_500,
            show_status_segment: true,
        }
    }
}

impl ScpConfig {
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
            .clamped()
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }

    pub fn clamped(mut self) -> Self {
        let trimmed = self.fallback_remote_dir.trim();
        if trimmed.is_empty() {
            self.fallback_remote_dir = "~".to_string();
        } else {
            self.fallback_remote_dir = trimmed.to_string();
        }
        self.auto_dismiss_ms = self.auto_dismiss_ms.clamp(1_000, 30_000);
        self
    }
}

/// Active external file drag hover state over a specific SSH terminal pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropHoverState {
    pub pane_id: PaneId,
    pub session_id: SessionId,
    pub host_label: String,
    pub target_dir: String,
    pub file_count: usize,
}

/// Lifecycle state of a drag-and-drop SFTP upload batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScpTransferStatus {
    Running,
    Completed {
        files_transferred: usize,
        directories_created: usize,
    },
    Cancelled,
    Failed(String),
}

impl ScpTransferStatus {
    pub fn is_running(&self) -> bool {
        matches!(self, Self::Running)
    }
}

/// Live & historical record of a single drag-and-drop SFTP upload batch.
#[derive(Clone, Debug)]
pub struct ScpTransferRecord {
    pub id: ScpTransferId,
    pub pane_id: PaneId,
    pub session_id: SessionId,
    pub host_label: String,
    pub target_dir: String,
    pub current_item: String,
    pub items_completed: usize,
    pub items_total: usize,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub status: ScpTransferStatus,
    pub cancel_token: TransferCancelToken,
    pub toast_dismissed: bool,
    pub started_at: Instant,
    pub last_sample_at: Instant,
    pub last_sample_bytes: u64,
    pub finished_at: Option<Instant>,
}

impl ScpTransferRecord {
    pub fn fraction(&self) -> f32 {
        match self.status {
            ScpTransferStatus::Completed { .. } => 1.0,
            _ if self.total_bytes > 0 => {
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "transfer progress ratio is clamped to [0.0, 1.0] for f32 UI progress bar"
                )]
                let ratio = (self.bytes_transferred as f64 / self.total_bytes as f64)
                    .clamp(0.0, 1.0) as f32;
                ratio
            }
            _ if self.items_total > 0 => {
                (self.items_completed as f32 / self.items_total as f32).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    pub fn is_visible_toast(&self, auto_dismiss: Duration) -> bool {
        if self.toast_dismissed {
            return false;
        }
        match self.status {
            ScpTransferStatus::Running | ScpTransferStatus::Failed(_) => true,
            ScpTransferStatus::Completed { .. } | ScpTransferStatus::Cancelled => {
                self.finished_at.is_none_or(|t| t.elapsed() < auto_dismiss)
            }
        }
    }
}

/// Plugin-private UI mutation messages dispatched through `HostAction::PluginMessage`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScpUiMsg {
    SetEnabled(bool),
    SetShowStatusSegment(bool),
    BeginEditFallbackDir,
    SetFallbackDirSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    CommitFallbackDir,
    CancelEditFallbackDir,
    CancelTransfer(ScpTransferId),
    DismissToast(ScpTransferId),
    ClearHistory,
}

/// Thread-safe shared state powering `ScpPlugin` and `ScpUiPlugin`.
pub struct ScpSharedState {
    active: Arc<AtomicBool>,
    revision: Arc<AtomicU64>,
    notify: Arc<tokio::sync::Notify>,
    next_transfer_id: AtomicU64,
    config: RwLock<ScpConfig>,
    cwds: RwLock<HashMap<SessionId, String>>,
    hover_by_pane: RwLock<HashMap<PaneId, DropHoverState>>,
    transfers: Arc<RwLock<Vec<ScpTransferRecord>>>,
    editing_fallback_dir: AtomicBool,
    fallback_dir_draft: RwLock<TextEditState>,
    session_registry: Arc<SshSessionRegistry>,
    runtime_handle: RwLock<Option<tokio::runtime::Handle>>,
    fallback_runtime: OnceLock<tokio::runtime::Runtime>,
}

impl Default for ScpSharedState {
    fn default() -> Self {
        Self::new()
    }
}

impl ScpSharedState {
    const MAX_HISTORY: usize = 30;

    pub fn new() -> Self {
        Self::with_session_registry(Arc::clone(SshSessionRegistry::global()))
    }

    /// Creates state wired to an injectable [`SshSessionRegistry`] for deterministic unit tests.
    pub fn with_session_registry(session_registry: Arc<SshSessionRegistry>) -> Self {
        Self {
            active: Arc::new(AtomicBool::new(false)),
            revision: Arc::new(AtomicU64::new(1)),
            notify: Arc::new(tokio::sync::Notify::new()),
            next_transfer_id: AtomicU64::new(1),
            config: RwLock::new(ScpConfig::default()),
            cwds: RwLock::new(HashMap::new()),
            hover_by_pane: RwLock::new(HashMap::new()),
            transfers: Arc::new(RwLock::new(Vec::new())),
            editing_fallback_dir: AtomicBool::new(false),
            fallback_dir_draft: RwLock::new(TextEditState::default()),
            session_registry,
            runtime_handle: RwLock::new(None),
            fallback_runtime: OnceLock::new(),
        }
    }

    /// Returns the shared [`tokio::sync::Notify`] signaled on every state revision bump.
    pub fn notify_handle(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.notify)
    }

    pub fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::Release);
        self.notify.notify_waiters();
    }

    /// Schedules a single one-shot wake after a completed/cancelled toast expires so the UI
    /// drops it smoothly without running a perpetual idle polling timer.
    fn schedule_toast_expiry_wake(&self, id: ScpTransferId, delay: Duration) {
        let handle = self
            .runtime_handle
            .read()
            .clone()
            .or_else(|| tokio::runtime::Handle::try_current().ok());
        let Some(handle) = handle else {
            return;
        };
        let active = Arc::clone(&self.active);
        let revision = Arc::clone(&self.revision);
        let notify = Arc::clone(&self.notify);
        let transfers = Arc::clone(&self.transfers);
        handle.spawn(async move {
            tokio::time::sleep(delay + Duration::from_millis(25)).await;
            if !active.load(Ordering::Acquire) {
                return;
            }
            let still_visible = transfers
                .read()
                .iter()
                .any(|r| r.id == id && !r.toast_dismissed);
            if still_visible {
                revision.fetch_add(1, Ordering::Release);
                notify.notify_waiters();
            }
        });
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn config(&self) -> ScpConfig {
        self.config.read().clone()
    }

    pub fn set_config(&self, cfg: ScpConfig) {
        *self.config.write() = cfg.clamped();
        self.bump_revision();
    }

    pub fn activate(&self, raw_cfg: Option<&toml::Value>, services: Option<&ServiceRegistry>) {
        self.active.store(true, Ordering::Release);
        self.set_config(ScpConfig::from_toml(raw_cfg));
        if let Some(svc) = services {
            self.sync_services(svc);
        }
        self.bump_revision();
    }

    pub fn deactivate(&self) {
        self.active.store(false, Ordering::Release);
        self.hover_by_pane.write().clear();
        self.editing_fallback_dir.store(false, Ordering::Release);
        for t in self.transfers.write().iter_mut() {
            if t.status.is_running() {
                t.cancel_token.cancel();
                t.status = ScpTransferStatus::Cancelled;
                t.finished_at = Some(Instant::now());
            }
        }
        self.bump_revision();
    }

    pub fn sync_services(&self, services: &ServiceRegistry) {
        if self.runtime_handle.read().is_none()
            && let Some(async_svc) = services.get::<AsyncRuntimeService>()
        {
            *self.runtime_handle.write() = Some(async_svc.handle().clone());
        }
    }

    pub fn tokio_handle(&self) -> tokio::runtime::Handle {
        if let Some(h) = self.runtime_handle.read().as_ref() {
            return h.clone();
        }
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            return h;
        }
        self.fallback_runtime
            .get_or_init(|| {
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .thread_name("pawsh-drag-sftp-io")
                    .build()
                    .expect("build fallback drag-and-drop SFTP Tokio runtime")
            })
            .handle()
            .clone()
    }

    pub fn session_registry(&self) -> &Arc<SshSessionRegistry> {
        &self.session_registry
    }

    /// Returns `true` if `session_id` belongs to a live registered SSH session.
    pub fn is_ssh_session(&self, session_id: SessionId) -> bool {
        self.session_registry
            .get(session_id)
            .is_some_and(|s| s.is_connected())
    }

    /// Records the latest OSC 7 working directory reported by a session.
    pub fn record_cwd(&self, session_id: SessionId, cwd: &str) {
        let trimmed = cwd.trim();
        if trimmed.is_empty() {
            return;
        }
        self.cwds.write().insert(session_id, trimmed.to_string());
        self.bump_revision();
    }

    /// Resolves the best remote target directory for preview/fallback:
    /// prefers OSC 7 CWD reported by the session, otherwise `config.fallback_remote_dir`.
    pub fn resolve_display_target_dir(&self, session_id: SessionId) -> String {
        if let Some(cwd) = self.cwds.read().get(&session_id)
            && !cwd.trim().is_empty()
        {
            return cwd.clone();
        }
        self.config.read().fallback_remote_dir.clone()
    }

    pub fn forget_session(&self, session_id: SessionId) {
        self.cwds.write().remove(&session_id);
        self.hover_by_pane
            .write()
            .retain(|_, h| h.session_id != session_id);
        self.bump_revision();
    }

    /// Updates drag-hover state for `pane_id`. Ignores non-SSH (local) sessions cleanly!
    pub fn handle_files_hover(
        &self,
        pane_id: PaneId,
        session_id: SessionId,
        hovering: bool,
        count: usize,
    ) -> bool {
        if !self.is_active() || !self.config.read().enabled {
            self.hover_by_pane.write().remove(&pane_id);
            return false;
        }
        if !hovering {
            let removed = self.hover_by_pane.write().remove(&pane_id).is_some();
            if removed {
                self.bump_revision();
            }
            return removed;
        }

        let Some(live) = self.session_registry.get(session_id) else {
            // Local shell pane — never show drag-and-drop SFTP overlay.
            return false;
        };
        if !live.is_connected() {
            return false;
        }

        let hover = DropHoverState {
            pane_id,
            session_id,
            host_label: live.profile().display_address(),
            target_dir: self.resolve_display_target_dir(session_id),
            file_count: count,
        };
        self.hover_by_pane.write().insert(pane_id, hover);
        self.bump_revision();
        true
    }

    pub fn hover_for_pane(&self, pane_id: PaneId) -> Option<DropHoverState> {
        self.hover_by_pane.read().get(&pane_id).cloned()
    }

    /// Handles external files dropped onto a pane: ignores local sessions, and spawns a
    /// non-blocking async pipelined SFTP upload for live SSH sessions.
    pub fn handle_files_dropped(
        self: &Arc<Self>,
        pane_id: PaneId,
        session_id: SessionId,
        paths: Vec<PathBuf>,
    ) -> Option<ScpTransferId> {
        self.hover_by_pane.write().remove(&pane_id);
        let cfg = self.config();
        if !self.is_active() || !cfg.enabled || paths.is_empty() {
            self.bump_revision();
            return None;
        }

        let live = self.session_registry.get(session_id)?;
        if !live.is_connected() {
            self.bump_revision();
            return None;
        }

        let osc7_cwd = self.cwds.read().get(&session_id).cloned();
        let initial_target_dir = osc7_cwd
            .clone()
            .unwrap_or_else(|| cfg.fallback_remote_dir.clone());
        let host_label = live.profile().display_address();
        let first_name = paths
            .first()
            .and_then(|p| p.file_name())
            .map_or_else(|| "files".to_string(), |n| n.to_string_lossy().into_owned());

        let tid = ScpTransferId(self.next_transfer_id.fetch_add(1, Ordering::Relaxed));
        let cancel_token = TransferCancelToken::new();
        let now = Instant::now();
        let record = ScpTransferRecord {
            id: tid,
            pane_id,
            session_id,
            host_label,
            target_dir: initial_target_dir,
            current_item: first_name,
            items_completed: 0,
            items_total: paths.len().max(1),
            bytes_transferred: 0,
            total_bytes: 0,
            speed_bytes_per_sec: 0,
            status: ScpTransferStatus::Running,
            cancel_token: cancel_token.clone(),
            toast_dismissed: false,
            started_at: now,
            last_sample_at: now,
            last_sample_bytes: 0,
            finished_at: None,
        };

        {
            let mut list = self.transfers.write();
            list.insert(0, record);
            if list.len() > Self::MAX_HISTORY {
                list.truncate(Self::MAX_HISTORY);
            }
        }
        self.bump_revision();

        let shared = Arc::clone(self);
        let fallback_dir = cfg.fallback_remote_dir;

        self.tokio_handle().spawn(async move {
            if cancel_token.is_cancelled() {
                shared.finish_transfer(tid, Err(SftpError::Cancelled), &cancel_token);
                return;
            }

            let sftp = match SftpClient::from_live_session(live).await {
                Ok(client) => client,
                Err(err) => {
                    shared.finish_transfer(tid, Err(err), &cancel_token);
                    return;
                }
            };

            let resolved_dir = sftp
                .resolve_target_directory(osc7_cwd.as_deref(), &fallback_dir)
                .await;
            if let Some(rec) = shared.transfers.write().iter_mut().find(|r| r.id == tid) {
                rec.target_dir.clone_from(&resolved_dir);
            }
            shared.bump_revision();

            let shared_progress = Arc::clone(&shared);
            let on_progress = move |p: TransferProgress| {
                shared_progress.update_progress(tid, &p);
            };

            let res = sftp
                .upload_paths(&paths, &resolved_dir, &cancel_token, on_progress)
                .await;
            let _ = sftp.close().await;

            shared.finish_transfer(tid, res, &cancel_token);
        });

        Some(tid)
    }

    pub(crate) fn finish_transfer(
        &self,
        id: ScpTransferId,
        res: Result<SftpTransferSummary, SftpError>,
        cancel_token: &TransferCancelToken,
    ) {
        let mut schedule_expiry = false;
        let mut list = self.transfers.write();
        if let Some(rec) = list.iter_mut().find(|r| r.id == id) {
            rec.speed_bytes_per_sec = 0;
            if rec.finished_at.is_none() {
                rec.finished_at = Some(Instant::now());
            }
            if cancel_token.is_cancelled() || matches!(res, Err(SftpError::Cancelled)) {
                rec.status = ScpTransferStatus::Cancelled;
                schedule_expiry = !rec.toast_dismissed;
            } else {
                match res {
                    Ok(summary) => {
                        rec.bytes_transferred = summary.bytes_transferred;
                        rec.total_bytes = rec.total_bytes.max(summary.bytes_transferred);
                        let completed_count = if summary.files_transferred > 0 {
                            summary.files_transferred
                        } else {
                            summary.directories_created
                        };
                        rec.items_completed = completed_count;
                        rec.items_total = rec.items_total.max(completed_count);
                        rec.status = ScpTransferStatus::Completed {
                            files_transferred: summary.files_transferred,
                            directories_created: summary.directories_created,
                        };
                        tracing::info!(
                            transfer_id = id.0,
                            files = summary.files_transferred,
                            dirs = summary.directories_created,
                            "SCP transfer completed"
                        );
                        schedule_expiry = !rec.toast_dismissed;
                    }
                    Err(SftpError::Cancelled) => {
                        tracing::info!(transfer_id = id.0, "SCP transfer cancelled");
                        rec.status = ScpTransferStatus::Cancelled;
                        schedule_expiry = !rec.toast_dismissed;
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        tracing::error!(transfer_id = id.0, error = %msg, "SCP transfer failed");
                        rec.status = ScpTransferStatus::Failed(msg);
                    }
                }
            }
        }
        drop(list);
        self.bump_revision();
        if schedule_expiry {
            let delay = Duration::from_millis(self.config.read().auto_dismiss_ms);
            self.schedule_toast_expiry_wake(id, delay);
        }
    }

    fn update_progress(&self, id: ScpTransferId, p: &TransferProgress) {
        let mut list = self.transfers.write();
        if let Some(rec) = list.iter_mut().find(|r| r.id == id) {
            if !rec.status.is_running() {
                return;
            }
            rec.bytes_transferred = p.bytes_transferred;
            rec.total_bytes = p.total_bytes.max(p.bytes_transferred);
            rec.items_completed = p.items_completed;
            rec.items_total = p.items_total.max(1);
            if !p.current_item.is_empty() {
                rec.current_item.clone_from(&p.current_item);
            }

            let now = Instant::now();
            let dt = now.duration_since(rec.last_sample_at).as_secs_f64();
            if dt >= 0.2 {
                let delta = p.bytes_transferred.saturating_sub(rec.last_sample_bytes);
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "delta is non-negative and dt >= 0.2 so bytes/sec rate is finite and non-negative"
                )]
                let speed = (delta as f64 / dt).round() as u64;
                rec.speed_bytes_per_sec = speed;
                rec.last_sample_at = now;
                rec.last_sample_bytes = p.bytes_transferred;
            } else {
                let total_dt = now.duration_since(rec.started_at).as_secs_f64();
                if total_dt >= 0.05 {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "bytes_transferred is non-negative and total_dt >= 0.05 so bytes/sec rate is finite and non-negative"
                    )]
                    let speed = (p.bytes_transferred as f64 / total_dt).round() as u64;
                    rec.speed_bytes_per_sec = speed;
                }
            }
        }
        drop(list);
        self.bump_revision();
    }

    pub fn cancel_transfer(&self, id: ScpTransferId) -> bool {
        let mut list = self.transfers.write();
        if let Some(rec) = list.iter_mut().find(|r| r.id == id)
            && rec.status.is_running()
        {
            rec.cancel_token.cancel();
            rec.status = ScpTransferStatus::Cancelled;
            rec.speed_bytes_per_sec = 0;
            rec.finished_at = Some(Instant::now());
            let should_schedule = !rec.toast_dismissed;
            drop(list);
            self.bump_revision();
            if should_schedule {
                let delay = Duration::from_millis(self.config.read().auto_dismiss_ms);
                self.schedule_toast_expiry_wake(id, delay);
            }
            return true;
        }
        false
    }

    pub fn dismiss_toast(&self, id: ScpTransferId) {
        if let Some(rec) = self.transfers.write().iter_mut().find(|r| r.id == id) {
            rec.toast_dismissed = true;
        }
        self.bump_revision();
    }

    pub fn clear_history(&self) {
        self.transfers.write().retain(|r| r.status.is_running());
        self.bump_revision();
    }

    pub fn visible_toasts_for_pane(&self, pane_id: PaneId) -> Vec<ScpTransferRecord> {
        let auto_dismiss = Duration::from_millis(self.config.read().auto_dismiss_ms);
        self.transfers
            .read()
            .iter()
            .filter(|r| r.pane_id == pane_id && r.is_visible_toast(auto_dismiss))
            .take(3)
            .cloned()
            .collect()
    }

    pub fn has_any_visible_toasts(&self) -> bool {
        let auto_dismiss = Duration::from_millis(self.config.read().auto_dismiss_ms);
        self.transfers
            .read()
            .iter()
            .any(|r| r.is_visible_toast(auto_dismiss))
    }

    pub fn active_transfers(&self) -> Vec<ScpTransferRecord> {
        self.transfers
            .read()
            .iter()
            .filter(|r| r.status.is_running())
            .cloned()
            .collect()
    }

    pub fn all_transfers(&self) -> Vec<ScpTransferRecord> {
        self.transfers.read().clone()
    }

    #[cfg(test)]
    pub(crate) fn insert_transfer_for_test(&self, record: ScpTransferRecord) {
        self.transfers.write().insert(0, record);
    }

    pub fn is_editing_fallback_dir(&self) -> bool {
        self.editing_fallback_dir.load(Ordering::Acquire)
    }

    pub fn fallback_dir_draft(&self) -> String {
        self.fallback_dir_draft.read().text().to_string()
    }

    pub fn fallback_dir_edit_state(&self) -> TextEditState {
        self.fallback_dir_draft.read().clone()
    }

    pub fn begin_edit_fallback_dir(&self) {
        let cur = self.config.read().fallback_remote_dir.clone();
        *self.fallback_dir_draft.write() = TextEditState::new(cur);
        self.editing_fallback_dir.store(true, Ordering::Release);
        self.bump_revision();
    }

    pub fn set_fallback_dir_selection(&self, anchor: Option<usize>, cursor: usize) {
        if !self.is_editing_fallback_dir() {
            return;
        }
        self.fallback_dir_draft
            .write()
            .set_selection(anchor, cursor);
        self.bump_revision();
    }

    pub fn cancel_edit_fallback_dir(&self) {
        self.editing_fallback_dir.store(false, Ordering::Release);
        self.bump_revision();
    }

    pub fn edit_fallback_dir_insert(&self, text: &str) {
        if !self.is_editing_fallback_dir() {
            return;
        }
        if self.fallback_dir_draft.write().insert_single_line(text) {
            self.bump_revision();
        }
    }

    pub fn edit_fallback_dir_backspace(&self) {
        if !self.is_editing_fallback_dir() {
            return;
        }
        if self.fallback_dir_draft.write().backspace() {
            self.bump_revision();
        }
    }

    pub fn edit_fallback_dir_clear(&self) {
        if !self.is_editing_fallback_dir() {
            return;
        }
        self.fallback_dir_draft.write().clear();
        self.bump_revision();
    }

    pub fn handle_fallback_dir_keystroke(
        &self,
        keystroke: &gpui_kit::Keystroke,
        cx: &mut gpui_kit::App,
    ) -> TextEditOutcome {
        if !self.is_editing_fallback_dir() {
            return TextEditOutcome::Ignored;
        }
        let outcome = self
            .fallback_dir_draft
            .write()
            .handle_keystroke(keystroke, cx, false);
        if outcome.is_handled() {
            self.bump_revision();
        }
        outcome
    }

    pub fn copy_fallback_dir_selection(&self) -> Option<String> {
        if !self.is_editing_fallback_dir() {
            return None;
        }
        Some(
            self.fallback_dir_draft
                .read()
                .copy_text(false)
                .unwrap_or_default(),
        )
    }

    pub fn commit_fallback_dir(&self) -> ScpConfig {
        self.editing_fallback_dir.store(false, Ordering::Release);
        let draft = self.fallback_dir_draft.read().text().trim().to_string();
        let mut cfg = self.config.write();
        if !draft.is_empty() {
            cfg.fallback_remote_dir = draft;
        }
        let out = cfg.clone().clamped();
        *cfg = out.clone();
        drop(cfg);
        self.bump_revision();
        out
    }
}

/// Compact byte formatter (`"512 B"`, `"12.4 KB"`, `"4.8 MB"`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

/// Compact byte-rate formatter (`"2.4 MB/s"`).
pub fn format_rate(bytes_per_sec: u64) -> String {
    format!("{}/s", format_bytes(bytes_per_sec))
}
