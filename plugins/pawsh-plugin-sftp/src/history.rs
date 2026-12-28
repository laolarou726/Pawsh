//! Persistent bounded SFTP Transfer History log with off-UI-thread atomic persistence
//! (`pawsh_core::fs::atomic_write`) and GPUI history drawer renderer.

use crate::ACTIONS;
use crate::i18n::SftpKey;
use crate::state::{SftpInstanceKey, SftpUiMsg};
use crate::transfers::{TransferDirection, format_mtime};
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, ListSizingBehavior, ParentElement, SharedString,
    Styled, div, px,
};
use parking_lot::{Mutex, RwLock};
use pawsh_core::{format_bytes, format_duration_ms};
use pawsh_ui::components::{Badge, EmptyState, IconButton, VirtualList};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    ControlSize, HostActionSink, I18nUiExt, IconName, Tone, WorkspaceRenderView, render_icon,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum persisted transfer history entries kept on disk and in memory.
pub const MAX_TRANSFER_HISTORY_ENTRIES: usize = 200;

const HISTORY_SCHEMA_VERSION: u32 = 1;

#[inline]
const fn platform_mono_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "monospace"
    }
}

/// Terminal outcome recorded for a transfer history entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferHistoryStatus {
    Completed,
    Skipped,
    Cancelled,
    Failed,
}

/// Single persistent transfer history record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferHistoryEntry {
    pub id: u64,
    pub timestamp_unix_secs: u64,
    pub host_label: String,
    pub direction: TransferDirection,
    pub file_name: String,
    pub local_path: PathBuf,
    pub remote_path: String,
    #[serde(default)]
    pub is_directory: bool,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub duration_ms: u64,
    pub status: TransferHistoryStatus,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub resumed: bool,
    #[serde(default)]
    pub resumed_from_offset: u64,
}

/// Input payload for creating a new [`TransferHistoryEntry`].
#[derive(Clone, Debug)]
pub struct NewTransferHistoryRecord {
    pub host_label: String,
    pub direction: TransferDirection,
    pub file_name: String,
    pub local_path: PathBuf,
    pub remote_path: String,
    pub is_directory: bool,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub duration_ms: u64,
    pub status: TransferHistoryStatus,
    pub error: Option<String>,
    pub resumed_from_offset: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TransferHistoryFile {
    version: u32,
    entries: Vec<TransferHistoryEntry>,
}

/// Thread-safe, bounded persistent transfer history store.
pub struct TransferHistoryStore {
    next_id: AtomicU64,
    entries: Arc<RwLock<Vec<TransferHistoryEntry>>>,
    /// Serializes disk reads/writes off the UI thread so concurrent completions always persist
    /// the latest snapshot and never race to overwrite newer state with an older snapshot.
    persist_lock: Arc<Mutex<()>>,
    max_entries: usize,
    storage_path: Option<PathBuf>,
}

impl Default for TransferHistoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl TransferHistoryStore {
    /// Creates a store backed by the default per-user Pawsh data path.
    pub fn new() -> Self {
        Self::with_path_and_cap(default_history_path(), MAX_TRANSFER_HISTORY_ENTRIES)
    }

    /// Creates a store backed by an explicit file path (ideal for unit tests).
    pub fn with_path(path: PathBuf) -> Self {
        Self::with_path_and_cap(Some(path), MAX_TRANSFER_HISTORY_ENTRIES)
    }

    /// Creates an in-memory-only store (does not read or write disk).
    pub fn in_memory() -> Self {
        Self::with_path_and_cap(None, MAX_TRANSFER_HISTORY_ENTRIES)
    }

    pub fn with_path_and_cap(storage_path: Option<PathBuf>, max_entries: usize) -> Self {
        Self {
            next_id: AtomicU64::new(1),
            entries: Arc::new(RwLock::new(Vec::new())),
            persist_lock: Arc::new(Mutex::new(())),
            max_entries: max_entries.max(1),
            storage_path,
        }
    }

    pub fn storage_path(&self) -> Option<&Path> {
        self.storage_path.as_deref()
    }

    /// Loads persisted entries from disk (blocking I/O — call from `spawn_blocking`, never UI thread).
    pub fn load_from_disk(&self) -> std::io::Result<usize> {
        let Some(ref path) = self.storage_path else {
            return Ok(0);
        };
        let _disk_guard = self.persist_lock.lock();
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err),
        };
        let parsed: TransferHistoryFile = serde_json::from_slice(&bytes)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        let mut loaded = parsed.entries;
        loaded.truncate(self.max_entries);
        let max_id = loaded.iter().map(|e| e.id).max().unwrap_or(0);
        self.next_id.fetch_max(max_id + 1, Ordering::AcqRel);
        let count = loaded.len();
        *self.entries.write() = loaded;
        Ok(count)
    }

    /// Atomically writes the current entries snapshot to disk via `pawsh_core::fs::atomic_write`.
    pub fn save_snapshot_to_disk(
        path: &Path,
        entries: &[TransferHistoryEntry],
    ) -> std::io::Result<()> {
        let payload = TransferHistoryFile {
            version: HISTORY_SCHEMA_VERSION,
            entries: entries.to_vec(),
        };
        let json = serde_json::to_vec_pretty(&payload)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        pawsh_core::fs::atomic_write(path, &json)
    }

    /// Spawns a non-blocking background load from disk, invoking `on_loaded` once complete.
    pub fn spawn_load_async(
        self: &Arc<Self>,
        handle: &tokio::runtime::Handle,
        on_loaded: impl FnOnce() + Send + 'static,
    ) {
        let store = Arc::clone(self);
        handle.spawn(async move {
            let res = tokio::task::spawn_blocking(move || store.load_from_disk()).await;
            if let Ok(Err(err)) = res {
                tracing::debug!(%err, "failed to load SFTP transfer history from disk");
            }
            on_loaded();
        });
    }

    /// Appends a new entry at the head of the history log, enforces the bounded cap, and persists
    /// asynchronously off the UI thread when a storage path is configured.
    pub fn record(
        &self,
        rec: NewTransferHistoryRecord,
        handle: Option<&tokio::runtime::Handle>,
    ) -> TransferHistoryEntry {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let timestamp_unix_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let entry = TransferHistoryEntry {
            id,
            timestamp_unix_secs,
            host_label: rec.host_label,
            direction: rec.direction,
            file_name: rec.file_name,
            local_path: rec.local_path,
            remote_path: rec.remote_path,
            is_directory: rec.is_directory,
            bytes_transferred: rec.bytes_transferred,
            total_bytes: rec.total_bytes,
            duration_ms: rec.duration_ms,
            status: rec.status,
            error: rec.error,
            resumed: rec.resumed_from_offset > 0,
            resumed_from_offset: rec.resumed_from_offset,
        };

        {
            let mut guard = self.entries.write();
            guard.insert(0, entry.clone());
            if guard.len() > self.max_entries {
                guard.truncate(self.max_entries);
            }
        }

        self.schedule_persist(handle);
        entry
    }

    /// Clears all history entries and persists the empty log off the UI thread.
    pub fn clear(&self, handle: Option<&tokio::runtime::Handle>) {
        self.entries.write().clear();
        self.schedule_persist(handle);
    }

    fn schedule_persist(&self, handle: Option<&tokio::runtime::Handle>) {
        let Some(ref path) = self.storage_path else {
            return;
        };
        let path = path.clone();
        let entries = Arc::clone(&self.entries);
        let persist_lock = Arc::clone(&self.persist_lock);
        if let Some(h) = handle {
            h.spawn_blocking(move || {
                if let Err(err) = persist_latest_locked(&path, &entries, &persist_lock) {
                    tracing::debug!(path = %path.display(), %err, "failed to persist SFTP transfer history");
                }
            });
        } else if let Err(err) = persist_latest_locked(&path, &entries, &persist_lock) {
            tracing::debug!(path = %path.display(), %err, "failed to persist SFTP transfer history");
        }
    }

    pub fn snapshot(&self) -> Vec<TransferHistoryEntry> {
        self.entries.read().clone()
    }

    pub fn get(&self, id: u64) -> Option<TransferHistoryEntry> {
        self.entries.read().iter().find(|e| e.id == id).cloned()
    }

    pub fn len(&self) -> usize {
        self.entries.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.read().is_empty()
    }
}

fn persist_latest_locked(
    path: &Path,
    entries: &RwLock<Vec<TransferHistoryEntry>>,
    persist_lock: &Mutex<()>,
) -> std::io::Result<()> {
    let _disk_guard = persist_lock.lock();
    let latest = entries.read().clone();
    TransferHistoryStore::save_snapshot_to_disk(path, &latest)
}

/// Resolves the default per-user storage file path for persistent SFTP transfer history.
pub fn default_history_path() -> Option<PathBuf> {
    dirs::data_local_dir()
        .or_else(dirs::config_dir)
        .map(|base| base.join("pawsh").join("sftp_transfer_history.json"))
}

fn dispatch(
    sink: &HostActionSink,
    msg: SftpUiMsg,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the scrollable Transfer History list inside the Transfer Queue/History drawer.
pub fn render_transfer_history_list(
    entries: &[TransferHistoryEntry],
    active_key: SftpInstanceKey,
    connected: bool,
    compact: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let prefix = if compact { "drw" } else { "full" };

    if entries.is_empty() {
        return div()
            .id(SharedString::from(format!("sftp-{prefix}-history-scroll")))
            .w_full()
            .min_h_0()
            .max_h(px(160.0))
            .bg(theme.control_bg)
            .child(
                EmptyState::new(view.msg(SftpKey::HistoryEmpty), ct)
                    .icon(IconName::History)
                    .motion(motion),
            )
            .into_any_element();
    }

    let entries_rc: Rc<[TransferHistoryEntry]> = Rc::from(entries);
    let count = entries_rc.len();
    let theme_arc = Arc::clone(view.theme);
    let i18n_clone = view.i18n.as_ref().clone();
    let sink_rc = Rc::clone(sink);

    VirtualList::uniform_measured_item(
        SharedString::from(format!("sftp-{prefix}-history-scroll")),
        count,
        move |idx, _, _| {
            let Some(item) = entries_rc.get(idx) else {
                return div().into_any_element();
            };
            let theme = theme_arc.as_ref();
            let ct = &theme.components;
            let dir_icon = match item.direction {
                TransferDirection::Upload => IconName::Upload,
                TransferDirection::Download => IconName::Download,
            };
            let (status_color, status_tone, status_label) = match item.status {
                TransferHistoryStatus::Completed => (
                    theme.success,
                    Tone::Success,
                    i18n_clone.msg_shared(SftpKey::QueueCompleted),
                ),
                TransferHistoryStatus::Skipped => (
                    theme.text_muted,
                    Tone::Neutral,
                    i18n_clone.msg_shared(SftpKey::QueueSkipped),
                ),
                TransferHistoryStatus::Cancelled => (
                    theme.warning,
                    Tone::Warning,
                    i18n_clone.msg_shared(SftpKey::QueueCancelled),
                ),
                TransferHistoryStatus::Failed => (
                    theme.danger,
                    Tone::Danger,
                    i18n_clone.msg_shared(SftpKey::QueueFailed),
                ),
            };

            let meta_line = if let Some(ref err) = item.error {
                format!(
                    "{} · {} · {}",
                    format_mtime(Some(item.timestamp_unix_secs)),
                    format_duration_ms(item.duration_ms),
                    err
                )
            } else {
                format!(
                    "{} · {} · {}",
                    format_mtime(Some(item.timestamp_unix_secs)),
                    format_bytes(item.bytes_transferred),
                    format_duration_ms(item.duration_ms),
                )
            };

            let mut badges = div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .flex_shrink_0()
                .child(
                    Badge::new(status_label, ct)
                        .tone(status_tone)
                        .size(ControlSize::Xs),
                );
            if item.resumed {
                let offset_str = format_bytes(item.resumed_from_offset);
                badges = badges.child(
                    Badge::new(
                        i18n_clone.fmt_shared(SftpKey::queue_resumed_from(&offset_str)),
                        ct,
                    )
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
                );
            }
            if connected {
                badges = badges.child(
                    IconButton::new(
                        format!("sftp-{prefix}-hist-retry-{}", item.id),
                        IconName::RotateCcw,
                        ct,
                    )
                    .box_size(18.0)
                    .icon_size(11.0)
                    .tooltip(i18n_clone.msg_shared(SftpKey::HistoryRetry))
                    .motion(motion)
                    .on_click(dispatch(
                        &sink_rc,
                        SftpUiMsg::RetryTransferHistory {
                            key: active_key,
                            entry_id: item.id,
                        },
                    )),
                );
            }

            div()
                .w_full()
                .px(px(10.0))
                .py(px(5.0))
                .border_t_1()
                .border_color(theme.divider_hairline)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(render_icon(dir_icon, 12.0, status_color).flex_shrink_0())
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(ui_rem(11.0))
                                        .text_color(theme.text)
                                        .truncate()
                                        .child(SharedString::from(item.file_name.clone())),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .font_family(platform_mono_font())
                                .text_size(ui_rem(10.0))
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(SharedString::from(meta_line)),
                        ),
                )
                .child(badges)
                .into_any_element()
        },
    )
    .sizing_behavior(ListSizingBehavior::Infer)
    .motion(motion)
    .w_full()
    .min_h_0()
    .max_h(px(160.0))
    .bg(theme.control_bg)
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_history_persists_atomically_respects_cap_and_clears() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("pawsh-sftp-hist-{}-{nanos}", std::process::id()));
        let path = dir.join("history.json");

        let store = TransferHistoryStore::with_path_and_cap(Some(path.clone()), 3);
        for i in 0..5u64 {
            store.record(
                NewTransferHistoryRecord {
                    host_label: "ops@prod".to_string(),
                    direction: if i % 2 == 0 {
                        TransferDirection::Upload
                    } else {
                        TransferDirection::Download
                    },
                    file_name: format!("file_{i}.bin"),
                    local_path: PathBuf::from(format!("/local/file_{i}.bin")),
                    remote_path: format!("/remote/file_{i}.bin"),
                    is_directory: false,
                    bytes_transferred: 1024 * (i + 1),
                    total_bytes: 1024 * (i + 1),
                    duration_ms: 250,
                    status: TransferHistoryStatus::Completed,
                    error: None,
                    resumed_from_offset: if i == 4 { 512 } else { 0 },
                },
                None,
            );
        }

        // Bounded to 3 newest entries (file_4, file_3, file_2).
        let snap = store.snapshot();
        assert_eq!(snap.len(), 3);
        assert_eq!(snap[0].file_name, "file_4.bin");
        assert!(snap[0].resumed);
        assert_eq!(snap[0].resumed_from_offset, 512);
        assert_eq!(snap[2].file_name, "file_2.bin");

        // Reload in a fresh store instance from disk.
        let reloaded = TransferHistoryStore::with_path_and_cap(Some(path.clone()), 3);
        assert_eq!(reloaded.load_from_disk().unwrap(), 3);
        assert_eq!(reloaded.snapshot(), snap);

        // Clear persists empty history.
        reloaded.clear(None);
        assert!(reloaded.is_empty());
        let after_clear = TransferHistoryStore::with_path_and_cap(Some(path), 3);
        assert_eq!(after_clear.load_from_disk().unwrap(), 0);
        assert!(after_clear.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_async_history_records_serialize_without_stale_overwrites() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-sftp-hist-race-{}-{nanos}",
            std::process::id()
        ));
        let path = dir.join("history.json");

        let store = Arc::new(TransferHistoryStore::with_path_and_cap(
            Some(path.clone()),
            64,
        ));
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .unwrap();

        let total_records = 32usize;
        rt.block_on(async {
            let handle = tokio::runtime::Handle::current();
            let mut tasks = Vec::with_capacity(total_records);
            for idx in 0..total_records {
                let s = Arc::clone(&store);
                let h = handle.clone();
                tasks.push(tokio::spawn(async move {
                    s.record(
                        NewTransferHistoryRecord {
                            host_label: "ops@parallel".to_string(),
                            direction: if idx % 2 == 0 {
                                TransferDirection::Upload
                            } else {
                                TransferDirection::Download
                            },
                            file_name: format!("concurrent_{idx}.bin"),
                            local_path: PathBuf::from(format!("/local/concurrent_{idx}.bin")),
                            remote_path: format!("/remote/concurrent_{idx}.bin"),
                            is_directory: idx % 5 == 0,
                            bytes_transferred: 2048,
                            total_bytes: 2048,
                            duration_ms: 50,
                            status: TransferHistoryStatus::Completed,
                            error: None,
                            resumed_from_offset: 0,
                        },
                        Some(&h),
                    );
                }));
            }
            for t in tasks {
                t.await.unwrap();
            }
        });
        // Wait for every background `spawn_blocking` persist task to complete cleanly.
        rt.shutdown_timeout(std::time::Duration::from_secs(5));

        let expected = store.snapshot();
        assert_eq!(expected.len(), total_records);

        let reloaded = TransferHistoryStore::with_path_and_cap(Some(path), 64);
        assert_eq!(reloaded.load_from_disk().unwrap(), total_records);
        assert_eq!(reloaded.snapshot(), expected);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
