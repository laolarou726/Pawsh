//! SFTP transfer queue, cancellation tracking, path utilities, and compact human formatters.

use crate::state::SftpInstanceKey;
use parking_lot::RwLock;
use pawsh_ssh::{SshProfile, SshProfileSource, TransferCancelToken, TransferProgress};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Unique identifier for a queued or active SFTP transfer task.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TransferId(pub u64);

/// Direction of an SFTP transfer entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    pub items_completed: usize,
    pub items_total: usize,
    pub status: TransferStatus,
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

    pub fn can_resume(&self) -> bool {
        self.status.is_resumable()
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
            items_completed: 0,
            items_total: 1,
            status: TransferStatus::Queued,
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
            if offset > item.bytes_transferred {
                item.bytes_transferred = offset;
            }
        }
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
            let elapsed = now.duration_since(item.last_sample_at).as_secs_f64();
            if elapsed >= 0.2 {
                let delta = p.bytes_transferred.saturating_sub(item.last_sample_bytes);
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "delta is non-negative and elapsed >= 0.2 so bytes/sec rate is finite and non-negative"
                )]
                let speed = (delta as f64 / elapsed).round() as u64;
                item.speed_bytes_per_sec = speed;
                item.last_sample_at = now;
                item.last_sample_bytes = p.bytes_transferred;
            } else {
                let total_elapsed = now.duration_since(item.started_at).as_secs_f64();
                if total_elapsed >= 0.05 {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "bytes_transferred is non-negative and total_elapsed >= 0.05 so bytes/sec rate is finite and non-negative"
                    )]
                    let speed = (p.bytes_transferred as f64 / total_elapsed).round() as u64;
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
            item.status = TransferStatus::Skipped;
        }
    }

    pub fn mark_cancelled(&self, id: TransferId) {
        if let Some(item) = self.items.write().iter_mut().find(|i| i.id == id) {
            item.cancel_token.cancel();
            item.speed_bytes_per_sec = 0;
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

/// Formats a byte count compactly (`"0 B"`, `"1.4 KB"`, `"24.6 MB"`, `"2.1 GB"`).
pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;

    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        format!("{:.1} KB", b / KB)
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else if b < TB {
        format!("{:.2} GB", b / GB)
    } else {
        format!("{:.2} TB", b / TB)
    }
}

/// Formats a byte transfer speed (`"1.8 MB/s"`).
pub fn format_rate(bytes_per_sec: u64) -> String {
    format!("{}/s", format_bytes(bytes_per_sec))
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
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

/// Howard Hinnant's civil-from-days conversion (days since 1970-01-01 -> (Y, M, D)).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097).cast_unsigned();
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe.cast_signed() + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (
        y,
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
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
