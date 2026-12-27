//! SFTP transfer queue, cancellation tracking, path utilities, and compact human formatters.

use crate::state::SftpInstanceKey;
use parking_lot::RwLock;
use pawsh_ssh::{SshProfile, SshProfileSource, TransferCancelToken, TransferProgress};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Default maximum number of concurrent SFTP transfers running in parallel.
pub const DEFAULT_MAX_PARALLEL_TRANSFERS: usize = 3;

/// Minimum user-configurable parallel transfer concurrency.
pub const MIN_MAX_PARALLEL_TRANSFERS: usize = 1;

/// Maximum user-configurable parallel transfer concurrency.
pub const MAX_MAX_PARALLEL_TRANSFERS: usize = 8;

/// Default bounded automatic resume retry attempts after transient disconnects/failures.
pub const DEFAULT_MAX_AUTO_RESUME_RETRIES: u8 = 3;

/// Unique identifier for a queued or active SFTP transfer task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TransferId(pub u64);

/// Direction of an SFTP transfer entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Upload,
    Download,
}

/// Lifecycle status of a transfer entry in the queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransferStatus {
    Queued,
    Running,
    Completed,
    Skipped,
    Cancelled,
    Failed(String),
}

impl TransferStatus {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }

    pub fn is_finished(&self) -> bool {
        !self.is_active()
    }

    pub fn is_resumable(&self) -> bool {
        matches!(self, Self::Cancelled | Self::Failed(_))
    }
}

/// Single upload or download task tracked by [`TransferQueue`].
#[derive(Clone, Debug)]
pub struct TransferItem {
    pub id: TransferId,
    pub instance_key: SftpInstanceKey,
    pub direction: TransferDirection,
    pub label: String,
    pub local_path: PathBuf,
    pub remote_path: String,
    pub is_directory: bool,
    pub bytes_transferred: u64,
    pub resumed_from_offset: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub ewma_speed_bps: f64,
    pub items_completed: usize,
    pub items_total: usize,
    pub status: TransferStatus,
    pub retry_count: u8,
    pub max_retries: u8,
    pub auto_resuming: bool,
    pub was_resumed: bool,
    pub cancel_token: TransferCancelToken,
    pub started_at: Instant,
    pub last_sample_at: Instant,
    pub last_sample_bytes: u64,
}

impl TransferItem {
    pub fn fraction(&self) -> f32 {
        match self.status {
            TransferStatus::Completed | TransferStatus::Skipped => 1.0,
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

    /// Estimated remaining duration in milliseconds based on rolling throughput, or `None` if
    /// queued, completed, or speed is not yet measured.
    pub fn eta_ms(&self) -> Option<u64> {
        if !matches!(self.status, TransferStatus::Running) {
            return None;
        }
        estimate_eta_ms(
            self.total_bytes.saturating_sub(self.bytes_transferred),
            self.speed_bytes_per_sec,
        )
    }

    /// Wall-clock duration in milliseconds since this transfer started running.
    pub fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.started_at.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    pub fn can_resume(&self) -> bool {
        self.status.is_resumable()
    }
}

/// Computes estimated remaining transfer duration in milliseconds from remaining bytes and speed.
pub fn estimate_eta_ms(remaining_bytes: u64, speed_bytes_per_sec: u64) -> Option<u64> {
    if remaining_bytes == 0 || speed_bytes_per_sec == 0 {
        return None;
    }
    let secs = remaining_bytes as f64 / speed_bytes_per_sec as f64;
    if !secs.is_finite() || secs <= 0.0 {
        return None;
    }
    let ms = (secs * 1000.0).ceil();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "ms is finite, positive, and clamped below u64::MAX"
    )]
    let out = ms.min(u64::MAX as f64) as u64;
    Some(out.max(1))
}

/// Aggregate progress across all transfers currently tracked in [`TransferQueue`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TotalQueueProgress {
    pub active_count: usize,
    pub running_count: usize,
    pub queued_count: usize,
    pub completed_files: usize,
    pub total_files: usize,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub aggregate_speed_bps: u64,
    pub eta_ms: Option<u64>,
}

impl TotalQueueProgress {
    pub fn fraction(&self) -> f32 {
        if self.total_bytes > 0 {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "aggregate queue progress ratio is clamped to [0.0, 1.0] for f32 UI progress bar"
            )]
            let ratio =
                (self.bytes_transferred as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32;
            ratio
        } else if self.total_files > 0 {
            (self.completed_files as f32 / self.total_files as f32).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Computes aggregate queue progress (completed/total files, transferred/total bytes, combined
/// speed, and total ETA) from a snapshot slice of [`TransferItem`]s.
pub fn compute_total_queue_progress(items: &[TransferItem]) -> TotalQueueProgress {
    let mut agg = TotalQueueProgress::default();
    for item in items {
        let count_in_batch = !matches!(
            item.status,
            TransferStatus::Cancelled | TransferStatus::Failed(_)
        );
        match item.status {
            TransferStatus::Queued => {
                agg.active_count += 1;
                agg.queued_count += 1;
            }
            TransferStatus::Running => {
                agg.active_count += 1;
                agg.running_count += 1;
                agg.aggregate_speed_bps = agg
                    .aggregate_speed_bps
                    .saturating_add(item.speed_bytes_per_sec);
            }
            TransferStatus::Completed | TransferStatus::Skipped => {
                agg.completed_files += item.items_total.max(1);
            }
            TransferStatus::Cancelled | TransferStatus::Failed(_) => {}
        }
        if count_in_batch {
            agg.total_files += item.items_total.max(1);
            if matches!(item.status, TransferStatus::Running) {
                agg.completed_files += item.items_completed.min(item.items_total);
            }
            let item_total = item.total_bytes.max(item.bytes_transferred);
            let item_done = match item.status {
                TransferStatus::Completed | TransferStatus::Skipped => item_total,
                _ => item.bytes_transferred.min(item_total),
            };
            agg.bytes_transferred = agg.bytes_transferred.saturating_add(item_done);
            agg.total_bytes = agg.total_bytes.saturating_add(item_total);
        }
    }
    if agg.active_count > 0 {
        let remaining = agg.total_bytes.saturating_sub(agg.bytes_transferred);
        agg.eta_ms = estimate_eta_ms(remaining, agg.aggregate_speed_bps);
    }
    agg
}

/// Dynamic, lock-free-across-await bounded concurrency scheduler gate for parallel SFTP transfers.
///
/// Allows `1..=8` transfers to execute concurrently over P1.4's multiplexed `Arc<SftpClient>`
/// and applies live limit updates immediately without cancelling running tasks.
pub struct TransferConcurrencyGate {
    max_parallel: AtomicUsize,
    in_flight: AtomicUsize,
    notify: tokio::sync::Notify,
}

impl Default for TransferConcurrencyGate {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_PARALLEL_TRANSFERS)
    }
}

impl TransferConcurrencyGate {
    pub fn new(max_parallel: usize) -> Self {
        let clamped = max_parallel.clamp(MIN_MAX_PARALLEL_TRANSFERS, MAX_MAX_PARALLEL_TRANSFERS);
        Self {
            max_parallel: AtomicUsize::new(clamped),
            in_flight: AtomicUsize::new(0),
            notify: tokio::sync::Notify::new(),
        }
    }

    #[inline]
    pub fn max_parallel(&self) -> usize {
        self.max_parallel.load(Ordering::Acquire)
    }

    #[inline]
    pub fn in_flight_count(&self) -> usize {
        self.in_flight.load(Ordering::Acquire)
    }

    /// Updates the maximum concurrent transfer slots (`1..=8`) live and wakes queued waiters.
    pub fn set_max_parallel(&self, limit: usize) {
        let clamped = limit.clamp(MIN_MAX_PARALLEL_TRANSFERS, MAX_MAX_PARALLEL_TRANSFERS);
        self.max_parallel.store(clamped, Ordering::Release);
        self.notify.notify_waiters();
    }

    /// Wakes queued waiters (e.g. after cancelling a queued transfer).
    pub fn wake_waiters(&self) {
        self.notify.notify_waiters();
    }

    /// Acquires a bounded execution slot or returns `None` if `cancel` is triggered while waiting.
    pub async fn acquire(
        self: &Arc<Self>,
        cancel: &TransferCancelToken,
    ) -> Option<TransferSlotGuard> {
        loop {
            if cancel.is_cancelled() {
                return None;
            }
            let limit = self.max_parallel.load(Ordering::Acquire);
            let current = self.in_flight.load(Ordering::Acquire);
            if current < limit {
                if self
                    .in_flight
                    .compare_exchange(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    return Some(TransferSlotGuard {
                        gate: Arc::clone(self),
                    });
                }
                continue;
            }
            // Pin and enable the waiter BEFORE re-checking state so a concurrent
            // `notify_waiters()` cannot be missed between the check and `.await`.
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if cancel.is_cancelled() {
                return None;
            }
            if self.in_flight.load(Ordering::Acquire) < self.max_parallel.load(Ordering::Acquire) {
                continue;
            }
            let _ = tokio::time::timeout(Duration::from_millis(100), notified).await;
        }
    }
}

/// RAII slot guard automatically releasing a concurrency slot on drop and waking the next queued task.
pub struct TransferSlotGuard {
    gate: Arc<TransferConcurrencyGate>,
}

impl Drop for TransferSlotGuard {
    fn drop(&mut self) {
        self.gate.in_flight.fetch_sub(1, Ordering::AcqRel);
        self.gate.notify.notify_waiters();
    }
}

/// Thread-safe SFTP transfer queue shared between background Tokio workers and GPUI renders.
pub struct TransferQueue {
    next_id: AtomicU64,
    items: RwLock<Vec<TransferItem>>,
}

impl Default for TransferQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferQueue {
    const MAX_HISTORY: usize = 64;

    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            items: RwLock::new(Vec::new()),
        }
    }

    /// Appends a new queued transfer and returns `(TransferId, TransferCancelToken)`.
    pub fn enqueue(
        &self,
        direction: TransferDirection,
        label: impl Into<String>,
        local_path: PathBuf,
        remote_path: impl Into<String>,
        total_bytes: u64,
    ) -> (TransferId, TransferCancelToken) {
        self.enqueue_for_instance(
            SftpInstanceKey::Standalone,
            direction,
            label,
            local_path,
            remote_path,
            false,
            total_bytes,
        )
    }

    /// Appends a new queued transfer scoped to `instance_key` and returns `(TransferId, TransferCancelToken)`.
    #[allow(
        clippy::too_many_arguments,
        reason = "transfer enqueue accepts instance key, direction, label, local/remote paths, directory flag, and total size"
    )]
    pub fn enqueue_for_instance(
        &self,
        instance_key: SftpInstanceKey,
        direction: TransferDirection,
        label: impl Into<String>,
        local_path: PathBuf,
        remote_path: impl Into<String>,
        is_directory: bool,
        total_bytes: u64,
    ) -> (TransferId, TransferCancelToken) {
        let id = TransferId(self.next_id.fetch_add(1, Ordering::Relaxed));
        let token = TransferCancelToken::new();
        let now = Instant::now();
        let item = TransferItem {
            id,
            instance_key,
            direction,
            label: label.into(),
            local_path,
            remote_path: remote_path.into(),
            is_directory,
            bytes_transferred: 0,
            resumed_from_offset: 0,
            total_bytes,
            speed_bytes_per_sec: 0,
            ewma_speed_bps: 0.0,
            items_completed: 0,
            items_total: 1,
            status: TransferStatus::Queued,
            retry_count: 0,
            max_retries: DEFAULT_MAX_AUTO_RESUME_RETRIES,
            auto_resuming: false,
            was_resumed: false,
            cancel_token: token.clone(),
            started_at: now,
            last_sample_at: now,
            last_sample_bytes: 0,
        };
        let mut guard = self.items.write();
        guard.insert(0, item);
        if guard.len() > Self::MAX_HISTORY {
            // Trim oldest finished items first.
            while guard.len() > Self::MAX_HISTORY {
                if let Some(pos) = guard.iter().rposition(|i| i.status.is_finished()) {
                    guard.remove(pos);
                } else {
                    break;
                }
            }
        }
        (id, token)
    }

    /// Updates a transfer's initial directory flag and total byte count once probed asynchronously.
    pub fn update_initial_metadata(&self, id: TransferId, is_directory: bool, total_bytes: u64) {
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id) {
            item.is_directory = is_directory;
            if total_bytes > item.total_bytes {
                item.total_bytes = total_bytes;
            }
        }
    }

    /// Updates a transfer's destination path (e.g. after conflict resolution chooses Rename).
    pub fn update_target_paths(
        &self,
        id: TransferId,
        local_path: Option<PathBuf>,
        remote_path: Option<String>,
        label: Option<String>,
    ) {
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id) {
            if let Some(lp) = local_path {
                item.local_path = lp;
            }
            if let Some(rp) = remote_path {
                item.remote_path = rp;
            }
            if let Some(lbl) = label {
                item.label = lbl;
            }
        }
    }

    /// Records the byte offset a transfer resumed from.
    pub fn set_resumed_from_offset(&self, id: TransferId, offset: u64) {
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id) {
            item.resumed_from_offset = offset;
            item.was_resumed = offset > 0;
            if offset > item.bytes_transferred {
                item.bytes_transferred = offset;
            }
        }
    }

    /// Marks an active transfer as performing an automatic bounded reconnect/partial-failure resume.
    pub fn mark_auto_resuming(&self, id: TransferId, retry_attempt: u8, resumed_offset: u64) {
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id)
            && item.status.is_active()
        {
            item.retry_count = retry_attempt;
            item.auto_resuming = true;
            if resumed_offset > 0 {
                item.resumed_from_offset = resumed_offset;
                item.was_resumed = true;
            }
            item.speed_bytes_per_sec = 0;
            item.last_sample_at = Instant::now();
            item.last_sample_bytes = item.bytes_transferred;
        }
    }

    /// Computes aggregate progress across all transfers currently in the queue.
    pub fn total_progress(&self) -> TotalQueueProgress {
        let guard = self.items.read();
        compute_total_queue_progress(&guard)
    }

    /// Resets a `Cancelled` or `Failed` transfer item back to `Queued` with a fresh cancel token
    /// so it can be resumed cleanly in-place in the transfer queue UI.
    pub fn prepare_resume(&self, id: TransferId) -> Option<(TransferItem, TransferCancelToken)> {
        let mut guard = self.items.write();
        let item = guard.iter_mut().find(|i| i.id == id)?;
        if !item.status.is_resumable() {
            return None;
        }
        let token = TransferCancelToken::new();
        let now = Instant::now();
        item.cancel_token = token.clone();
        item.status = TransferStatus::Queued;
        item.speed_bytes_per_sec = 0;
        item.ewma_speed_bps = 0.0;
        item.retry_count = 0;
        item.auto_resuming = false;
        item.started_at = now;
        item.last_sample_at = now;
        item.last_sample_bytes = item.bytes_transferred;
        Some((item.clone(), token))
    }

    pub fn get(&self, id: TransferId) -> Option<TransferItem> {
        self.items.read().iter().find(|i| i.id == id).cloned()
    }

    pub fn mark_running(&self, id: TransferId) {
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id)
            && matches!(item.status, TransferStatus::Queued)
        {
            item.status = TransferStatus::Running;
            item.started_at = Instant::now();
            item.last_sample_at = item.started_at;
        }
    }

    pub fn update_progress(&self, id: TransferId, p: &TransferProgress) {
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id) {
            if !item.status.is_active() {
                return;
            }
            item.status = TransferStatus::Running;
            item.bytes_transferred = p.bytes_transferred;
            item.total_bytes = p.total_bytes.max(p.bytes_transferred);
            item.items_completed = p.items_completed;
            item.items_total = p.items_total.max(1);
            if !p.current_item.is_empty() {
                item.label.clone_from(&p.current_item);
            }

            let now = Instant::now();
            item.auto_resuming = false;
            let elapsed = now.duration_since(item.last_sample_at).as_secs_f64();
            if elapsed >= 0.2 {
                let delta = p.bytes_transferred.saturating_sub(item.last_sample_bytes);
                let instant_bps = delta as f64 / elapsed;
                // Exponentially weighted moving average (alpha = 0.35) for smooth real rolling speed & ETA.
                let rolling = if item.ewma_speed_bps <= 0.0 {
                    instant_bps
                } else {
                    0.35 * instant_bps + 0.65 * item.ewma_speed_bps
                };
                item.ewma_speed_bps = rolling;
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "rolling rate is finite and non-negative"
                )]
                let speed = rolling.round().max(0.0) as u64;
                item.speed_bytes_per_sec = speed;
                item.last_sample_at = now;
                item.last_sample_bytes = p.bytes_transferred;
            } else {
                let total_elapsed = now.duration_since(item.started_at).as_secs_f64();
                if total_elapsed >= 0.05 {
                    let net_bytes = p.bytes_transferred.saturating_sub(item.resumed_from_offset);
                    let bps = net_bytes as f64 / total_elapsed;
                    if item.ewma_speed_bps <= 0.0 {
                        item.ewma_speed_bps = bps;
                    }
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "net_bytes is non-negative and total_elapsed >= 0.05 so bytes/sec rate is finite and non-negative"
                    )]
                    let speed = bps.round().max(0.0) as u64;
                    item.speed_bytes_per_sec = speed;
                }
            }
        }
    }

    pub fn mark_completed(&self, id: TransferId, final_bytes: u64) {
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id) {
            item.bytes_transferred = final_bytes;
            item.total_bytes = item.total_bytes.max(final_bytes);
            item.items_completed = item.items_total.max(1);
            item.speed_bytes_per_sec = 0;
            item.auto_resuming = false;
            item.status = TransferStatus::Completed;
            tracing::info!(
                transfer_id = id.0,
                direction = ?item.direction,
                bytes = final_bytes,
                "SFTP transfer completed"
            );
        }
    }

    pub fn mark_skipped(&self, id: TransferId) {
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id) {
            item.speed_bytes_per_sec = 0;
            item.auto_resuming = false;
            item.status = TransferStatus::Skipped;
        }
    }

    pub fn mark_cancelled(&self, id: TransferId) {
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id) {
            item.cancel_token.cancel();
            item.speed_bytes_per_sec = 0;
            item.auto_resuming = false;
            item.status = TransferStatus::Cancelled;
        }
    }

    pub fn mark_failed(&self, id: TransferId, err: impl Into<String>) {
        let err_msg = err.into();
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id) {
            tracing::error!(
                transfer_id = id.0,
                direction = ?item.direction,
                error = %err_msg,
                "SFTP transfer failed"
            );
            item.speed_bytes_per_sec = 0;
            item.auto_resuming = false;
            item.status = TransferStatus::Failed(err_msg);
        }
    }

    pub fn cancel(&self, id: TransferId) -> bool {
        let mut guard = self.items.write();
        if let Some(item) = guard.iter_mut().find(|i| i.id == id)
            && item.status.is_active()
        {
            item.cancel_token.cancel();
            item.status = TransferStatus::Cancelled;
            item.speed_bytes_per_sec = 0;
            return true;
        }
        false
    }

    pub fn cancel_all(&self) {
        for item in self.items.write().iter_mut() {
            if item.status.is_active() {
                item.cancel_token.cancel();
                item.status = TransferStatus::Cancelled;
                item.speed_bytes_per_sec = 0;
            }
        }
    }

    pub fn clear_finished(&self) {
        self.items.write().retain(|i| i.status.is_active());
    }

    pub fn active_count(&self) -> usize {
        self.items
            .read()
            .iter()
            .filter(|i| i.status.is_active())
            .count()
    }

    pub fn len(&self) -> usize {
        self.items.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.read().is_empty()
    }

    pub fn snapshot(&self) -> Vec<TransferItem> {
        self.items.read().clone()
    }
}

/// Computes the parent directory of a POSIX remote path (`"/"` stays `"/"`).
pub fn remote_parent_path(path: &str) -> String {
    let normalized = normalize_remote_path(path);
    if normalized == "/" {
        return "/".to_string();
    }
    match normalized.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(idx) => normalized[..idx].to_string(),
    }
}

/// Normalizes a POSIX remote path (collapses redundant slashes, trims trailing slash except root).
pub fn normalize_remote_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return "/".to_string();
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in trimmed.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", parts.join("/"))
    }
}

/// Splits a remote POSIX path into clickable `(label, full_path)` breadcrumb segments.
pub fn remote_breadcrumbs(path: &str) -> Vec<(String, String)> {
    let norm = normalize_remote_path(path);
    let mut crumbs = vec![("/".to_string(), "/".to_string())];
    if norm == "/" {
        return crumbs;
    }
    let mut acc = String::new();
    for seg in norm.trim_start_matches('/').split('/') {
        if seg.is_empty() {
            continue;
        }
        acc.push('/');
        acc.push_str(seg);
        crumbs.push((seg.to_string(), acc.clone()));
    }
    crumbs
}

/// Formats a POSIX permission mode (`0o755`) as `"rwxr-xr-x"`.
pub fn format_permissions_rwx(mode: u32) -> String {
    let m = mode & 0o777;
    let mut s = String::with_capacity(9);
    for shift in [6, 3, 0] {
        let bits = (m >> shift) & 0o7;
        s.push(if (bits & 4) != 0 { 'r' } else { '-' });
        s.push(if (bits & 2) != 0 { 'w' } else { '-' });
        s.push(if (bits & 1) != 0 { 'x' } else { '-' });
    }
    s
}

/// Formats a POSIX permission mode as 4-digit octal (`"0755"`).
pub fn format_permissions_octal(mode: u32) -> String {
    format!("{:04o}", mode & 0o7777)
}

/// Parses a user-entered octal permission string (`"755"`, `"0644"`, `"0o755"`).
pub fn parse_octal_mode(input: &str) -> Option<u32> {
    let cleaned = input
        .trim()
        .strip_prefix("0o")
        .or_else(|| input.trim().strip_prefix("0O"))
        .unwrap_or_else(|| input.trim());
    if cleaned.is_empty() || cleaned.len() > 4 {
        return None;
    }
    let val = u32::from_str_radix(cleaned, 8).ok()?;
    (val <= 0o7777).then_some(val)
}

/// Formats a Unix epoch timestamp (seconds) as compact UTC `YYYY-MM-DD HH:MM`.
pub fn format_mtime(mtime_secs: Option<u64>) -> String {
    let Some(secs) = mtime_secs else {
        return "—".to_string();
    };
    let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX);
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let (year, month, day) = pawsh_core::civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

/// Extracts Unix seconds from `SystemTime`.
pub fn system_time_to_unix_secs(t: SystemTime) -> Option<u64> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// Parses a quick-connect SFTP target (`[sftp://][user@]host[:port]`) into an [`SshProfile`].
pub fn parse_quick_connect_target(raw: &str) -> Result<SshProfile, String> {
    let trimmed = raw
        .trim()
        .strip_prefix("sftp://")
        .or_else(|| raw.trim().strip_prefix("ssh://"))
        .unwrap_or_else(|| raw.trim());
    if trimmed.is_empty() {
        return Err("Enter host or user@host[:port]".to_string());
    }

    let (username, host_port) = match trimmed.split_once('@') {
        Some((u, rest)) if !u.trim().is_empty() => (u.trim().to_string(), rest.trim()),
        Some((_, rest)) => (default_username(), rest.trim()),
        None => (default_username(), trimmed),
    };

    let (host, port) = if let Some(rest) = host_port.strip_prefix('[') {
        let Some((ipv6, after)) = rest.split_once(']') else {
            return Err("Invalid IPv6 bracket syntax".to_string());
        };
        let port = if let Some(p_str) = after.strip_prefix(':') {
            p_str
                .parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .ok_or_else(|| format!("Invalid port '{p_str}'"))?
        } else if after.is_empty() {
            22
        } else {
            return Err(format!("Unexpected suffix '{after}'"));
        };
        (ipv6.to_string(), port)
    } else if let Some((h, p_str)) = host_port.rsplit_once(':')
        && !h.contains(':')
    {
        let port = p_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| format!("Invalid port '{p_str}'"))?;
        (h.trim().to_string(), port)
    } else {
        (host_port.to_string(), 22)
    };

    if host.is_empty() {
        return Err("Hostname cannot be empty".to_string());
    }

    let label = if port == 22 {
        format!("{username}@{host}")
    } else {
        format!("{username}@{host}:{port}")
    };
    let mut profile = SshProfile::new(label, host, username);
    profile.port = port;
    profile.source = SshProfileSource::QuickConnect;
    Ok(profile)
}

fn default_username() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "root".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::format_duration_ms;

    #[test]
    fn eta_and_total_queue_progress_compute_accurate_aggregate_metrics() {
        assert_eq!(estimate_eta_ms(0, 1000), None);
        assert_eq!(estimate_eta_ms(1000, 0), None);
        assert_eq!(estimate_eta_ms(2_000, 1_000), Some(2_000));
        assert_eq!(
            format_duration_ms(estimate_eta_ms(65_000, 1_000).unwrap()),
            "1m 05s"
        );

        let queue = TransferQueue::new();
        let (id1, _) = queue.enqueue(
            TransferDirection::Upload,
            "a.bin",
            PathBuf::from("/local/a.bin"),
            "/remote/a.bin",
            1_000,
        );
        let (id2, _) = queue.enqueue(
            TransferDirection::Upload,
            "b.bin",
            PathBuf::from("/local/b.bin"),
            "/remote/b.bin",
            3_000,
        );
        let (id3, _) = queue.enqueue(
            TransferDirection::Download,
            "c.bin",
            PathBuf::from("/local/c.bin"),
            "/remote/c.bin",
            2_000,
        );

        queue.mark_completed(id1, 1_000);
        queue.mark_running(id2);
        {
            let mut guard = queue.items.write();
            if let Some(item) = guard.iter_mut().find(|i| i.id == id2) {
                item.bytes_transferred = 1_500;
                item.speed_bytes_per_sec = 500;
            }
        }
        // id3 stays Queued (0 / 2_000)

        let agg = queue.total_progress();
        assert_eq!(agg.active_count, 2);
        assert_eq!(agg.running_count, 1);
        assert_eq!(agg.queued_count, 1);
        assert_eq!(agg.completed_files, 1);
        assert_eq!(agg.total_files, 3);
        assert_eq!(agg.bytes_transferred, 2_500);
        assert_eq!(agg.total_bytes, 6_000);
        assert_eq!(agg.aggregate_speed_bps, 500);
        // Remaining 3_500 bytes at 500 B/s => 7_000 ms (7.0s)
        assert_eq!(agg.eta_ms, Some(7_000));
        assert_eq!(format_duration_ms(agg.eta_ms.unwrap()), "7.0s");
        assert!((agg.fraction() - (2_500.0 / 6_000.0)).abs() < 0.001);

        // Item-level ETA for id2: 1_500 remaining at 500 B/s => 3_000 ms
        assert_eq!(queue.get(id2).unwrap().eta_ms(), Some(3_000));
        assert_eq!(queue.get(id1).unwrap().eta_ms(), None);
        assert_eq!(queue.get(id3).unwrap().eta_ms(), None);
    }

    #[tokio::test]
    async fn concurrency_gate_bounds_parallel_slots_and_wakes_on_cancel_or_limit_increase() {
        let gate = Arc::new(TransferConcurrencyGate::new(3));
        assert_eq!(gate.max_parallel(), 3);
        let cancel = TransferCancelToken::new();

        let g1 = gate.acquire(&cancel).await.unwrap();
        let g2 = gate.acquire(&cancel).await.unwrap();
        let g3 = gate.acquire(&cancel).await.unwrap();
        assert_eq!(gate.in_flight_count(), 3);

        // 4th acquisition blocks until cancelled or a slot is released.
        let cancel4 = TransferCancelToken::new();
        let gate4 = Arc::clone(&gate);
        let c4 = cancel4.clone();
        let waiter = tokio::spawn(async move { gate4.acquire(&c4).await.is_some() });
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!waiter.is_finished());

        cancel4.cancel();
        gate.wake_waiters();
        assert!(!waiter.await.unwrap());

        // Raising limit live immediately unblocks a waiting 4th slot (well below 100ms timeout).
        let gate5 = Arc::clone(&gate);
        let c5 = cancel.clone();
        let waiter5 = tokio::spawn(async move { gate5.acquire(&c5).await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        let t0 = Instant::now();
        gate.set_max_parallel(4);
        let g4 = waiter5.await.unwrap().unwrap();
        assert!(
            t0.elapsed() < Duration::from_millis(60),
            "expected immediate Notify wakeup, took {:?}",
            t0.elapsed()
        );
        assert_eq!(gate.in_flight_count(), 4);

        drop((g1, g2, g3, g4));
        assert_eq!(gate.in_flight_count(), 0);
    }
}
