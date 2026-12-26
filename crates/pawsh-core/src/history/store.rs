//! Pure-Rust ACID `redb` command history database and non-blocking background [`HistoryService`].
//!
//! # Architecture & Threading Invariant
//! - [`HistoryDatabase`] owns the embedded `redb::Database` handle with three B+tree tables:
//!   - `history_records`: `u64` (`id`) → JSON-encoded [`HistoryRecord`]
//!   - `history_by_time`: `(i64, u64)` (`(timestamp_ms, id)`) → `()` (O(log N) oldest-entry pruning
//!     and chronological range scans)
//!   - `history_meta`: `&str` → `&[u8]` (monotonic `next_id`, idempotent `shell_history_imported_v1`)
//! - [`HistoryService`] opens and writes `redb` STRICTLY on a dedicated background Tokio blocking
//!   worker (NEVER on the GPUI UI thread!). Reads for fish-style ghost text and Ctrl+R fuzzy
//!   search hit an in-memory `RwLock<Vec<HistoryRecord>>` snapshot cache updated atomically by the
//!   background worker.

use crate::history::importer::{
    ShellHistoryKind, discover_shell_history_paths, import_shell_histories_from_paths,
};
use crate::history::query::{
    GhostSuggestion, GhostTextContext, HistoryFilter, HistoryMatch, compute_ghost_suggestion,
    search_history,
};
use crate::history::{
    DEFAULT_MAX_HISTORY_ENTRIES, HISTORY_SYNC_SCHEMA_VERSION, HistoryDedupKey,
    HistoryPrivacyPolicy, HistoryRecord, MAX_HISTORY_ENTRIES, MAX_SYNC_HISTORY_RECORDS,
    MIN_HISTORY_ENTRIES, NewHistoryEntry,
};
use parking_lot::RwLock;
use redb::{Database, ReadableDatabase, ReadableTable, ReadableTableMetadata, TableDefinition};
use rustc_hash::{FxBuildHasher, FxHashSet};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use thiserror::Error;
use tokio::sync::{Notify, mpsc, oneshot};

const RECORDS_TABLE: TableDefinition<u64, &[u8]> = TableDefinition::new("history_records");
const BY_TIME_TABLE: TableDefinition<(i64, u64), ()> = TableDefinition::new("history_by_time");
const META_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("history_meta");

const META_NEXT_ID: &str = "next_id";
const META_SHELL_IMPORTED_V1: &str = "shell_history_imported_v1";

/// Bounded cache size for `redb` page cache (4 MiB).
const REDB_CACHE_BYTES: usize = 4 * 1024 * 1024;
/// Bounded channel capacity for non-blocking background history writes.
const WORKER_CHANNEL_CAPACITY: usize = 2_048;

/// Errors returned by [`HistoryDatabase`] or [`HistoryService`].
#[derive(Debug, Error)]
pub enum HistoryStoreError {
    #[error("failed to create history database directory `{path}`: {source}")]
    CreateDir {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("redb database error: {0}")]
    Database(String),
    #[error("history record serialization error: {0}")]
    Serialization(String),
    #[error("invalid history sync payload: {0}")]
    InvalidSyncPayload(String),
    #[error("history background worker is unavailable")]
    WorkerClosed,
}

/// Summary returned after running the idempotent first-run shell history importer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryImportReport {
    /// `true` if import actually ran (false when already marked imported in `redb`).
    pub performed: bool,
    pub files_read: usize,
    pub entries_scanned: usize,
    pub entries_imported: usize,
    pub entries_skipped: usize,
}

/// Bounded portable snapshot exported for encrypted Cloud Sync (`history` personal scope).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistorySyncSnapshot {
    pub schema_version: u32,
    pub exported_at_ms: i64,
    pub records: Vec<HistoryRecord>,
}

impl HistorySyncSnapshot {
    /// Validates structural integrity and bounds of a deserialized sync snapshot, rejecting
    /// corrupted or unsupported payloads rather than silently ignoring them.
    pub fn validate(&self) -> Result<(), HistoryStoreError> {
        if self.schema_version != HISTORY_SYNC_SCHEMA_VERSION {
            return Err(HistoryStoreError::InvalidSyncPayload(format!(
                "unsupported history sync schema version {} (expected {})",
                self.schema_version, HISTORY_SYNC_SCHEMA_VERSION
            )));
        }
        if self.records.len() > MAX_SYNC_HISTORY_RECORDS {
            return Err(HistoryStoreError::InvalidSyncPayload(format!(
                "history sync snapshot contains {} records, exceeding limit of {}",
                self.records.len(),
                MAX_SYNC_HISTORY_RECORDS
            )));
        }
        for (idx, rec) in self.records.iter().enumerate() {
            if rec.command.trim().is_empty() {
                return Err(HistoryStoreError::InvalidSyncPayload(format!(
                    "history sync record at index {idx} has an empty command"
                )));
            }
            if rec.timestamp_ms < 0 {
                return Err(HistoryStoreError::InvalidSyncPayload(format!(
                    "history sync record at index {idx} has negative timestamp {}",
                    rec.timestamp_ms
                )));
            }
        }
        Ok(())
    }
}

/// Result summary returned after an idempotent Cloud Sync history merge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryMergeStats {
    pub incoming: usize,
    pub inserted: usize,
    pub deduplicated: usize,
    pub pruned: usize,
}

/// Synchronous embedded pure-Rust `redb` command history store.
///
/// Always operate on [`HistoryDatabase`] from a background worker thread or unit test — never
/// from the GPUI UI thread (use [`HistoryService`] for non-blocking app integration).
pub struct HistoryDatabase {
    db: Database,
    max_entries: usize,
}

impl HistoryDatabase {
    /// Opens or creates an embedded `redb` database at `path` with retention cap `max_entries`.
    pub fn open(path: impl AsRef<Path>, max_entries: usize) -> Result<Self, HistoryStoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && !parent.exists()
        {
            std::fs::create_dir_all(parent).map_err(|source| HistoryStoreError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }

        let db = Database::builder()
            .set_cache_size(REDB_CACHE_BYTES)
            .create(path)
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;

        // Ensure all three tables exist inside an initial ACID write transaction so subsequent
        // read transactions never fail with TableDoesNotExist.
        let write_txn = db
            .begin_write()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        {
            let _ = write_txn
                .open_table(RECORDS_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let _ = write_txn
                .open_table(BY_TIME_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let _ = write_txn
                .open_table(META_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        }
        write_txn
            .commit()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;

        Ok(Self {
            db,
            max_entries: max_entries.clamp(MIN_HISTORY_ENTRIES, MAX_HISTORY_ENTRIES),
        })
    }

    /// Returns the currently configured maximum entry retention cap.
    #[inline]
    #[must_use]
    pub const fn max_entries(&self) -> usize {
        self.max_entries
    }

    /// Updates the maximum entry retention cap and immediately prunes excess oldest records.
    pub fn set_max_entries(&mut self, max_entries: usize) -> Result<usize, HistoryStoreError> {
        self.max_entries = max_entries.clamp(MIN_HISTORY_ENTRIES, MAX_HISTORY_ENTRIES);
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let pruned = {
            let mut records = write_txn
                .open_table(RECORDS_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let mut by_time = write_txn
                .open_table(BY_TIME_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            prune_excess_in_txn(&mut records, &mut by_time, self.max_entries)?
        };
        write_txn
            .commit()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        Ok(pruned)
    }

    /// Returns the number of records currently stored in `redb`.
    pub fn count(&self) -> Result<usize, HistoryStoreError> {
        let read_txn = self
            .db
            .begin_read()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let table = read_txn
            .open_table(RECORDS_TABLE)
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let len = table
            .len()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        Ok(usize::try_from(len).unwrap_or(usize::MAX))
    }

    /// Returns `true` when first-run external shell history import has already been persisted.
    pub fn is_shell_history_imported(&self) -> Result<bool, HistoryStoreError> {
        let read_txn = self
            .db
            .begin_read()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let meta = read_txn
            .open_table(META_TABLE)
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let marker = meta
            .get(META_SHELL_IMPORTED_V1)
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        Ok(marker.is_some())
    }

    /// Persists the idempotent `shell_history_imported_v1` marker in `redb`.
    pub fn mark_shell_history_imported(&self) -> Result<(), HistoryStoreError> {
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        {
            let mut meta = write_txn
                .open_table(META_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            meta.insert(META_SHELL_IMPORTED_V1, &b"1"[..])
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        }
        write_txn
            .commit()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        Ok(())
    }

    /// Applies `policy` (space-prefix skip, exclude regexes, and mandatory P1.5 secret redaction)
    /// and inserts `entry` into `redb`, enforcing `self.max_entries`.
    ///
    /// Returns `Ok(None)` when skipped by privacy rules, or `Ok(Some(record))` when persisted.
    pub fn insert_entry(
        &self,
        entry: &NewHistoryEntry,
        policy: &HistoryPrivacyPolicy,
    ) -> Result<Option<HistoryRecord>, HistoryStoreError> {
        let Some(sanitized_cmd) = policy.prepare_command(entry) else {
            return Ok(None);
        };

        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let record = {
            let mut meta = write_txn
                .open_table(META_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let mut records = write_txn
                .open_table(RECORDS_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let mut by_time = write_txn
                .open_table(BY_TIME_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;

            let id = allocate_next_id(&mut meta)?;
            let record = HistoryRecord {
                id,
                command: sanitized_cmd,
                cwd: entry.cwd.clone(),
                host: entry.host.clone(),
                shell: entry.shell.clone(),
                exit_code: entry.exit_code,
                duration_ms: entry.duration_ms,
                timestamp_ms: entry.timestamp_ms.max(0),
            };
            let encoded = serde_json::to_vec(&record)
                .map_err(|e| HistoryStoreError::Serialization(e.to_string()))?;
            records
                .insert(id, encoded.as_slice())
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            by_time
                .insert((record.timestamp_ms, id), ())
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let _ = prune_excess_in_txn(&mut records, &mut by_time, self.max_entries)?;
            record
        };
        write_txn
            .commit()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        Ok(Some(record))
    }

    /// Inserts a batch of [`NewHistoryEntry`] items in a single ACID transaction, applying
    /// `policy` to every entry, deduplicating against existing records, and enforcing retention.
    pub fn insert_batch(
        &self,
        entries: &[NewHistoryEntry],
        policy: &HistoryPrivacyPolicy,
        mark_imported: bool,
    ) -> Result<(usize, usize), HistoryStoreError> {
        let mut prepared: Vec<(&NewHistoryEntry, String)> = Vec::with_capacity(entries.len());
        let mut skipped = 0usize;
        for entry in entries {
            if let Some(cmd) = policy.prepare_command(entry) {
                prepared.push((entry, cmd));
            } else {
                skipped += 1;
            }
        }

        let existing_keys = self.load_dedup_keys()?;

        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let inserted = {
            let mut meta = write_txn
                .open_table(META_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let mut records = write_txn
                .open_table(RECORDS_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let mut by_time = write_txn
                .open_table(BY_TIME_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;

            let mut seen = existing_keys;
            let mut inserted_count = 0usize;
            for (entry, cmd) in prepared {
                let ts = entry.timestamp_ms.max(0);
                let dedup = HistoryDedupKey {
                    timestamp_ms: ts,
                    command: cmd.clone(),
                    cwd: entry.cwd.clone(),
                    host: entry.host.clone(),
                    shell: entry.shell.clone(),
                    exit_code: entry.exit_code,
                };
                if !seen.insert(dedup) {
                    skipped += 1;
                    continue;
                }
                let id = allocate_next_id(&mut meta)?;
                let rec = HistoryRecord {
                    id,
                    command: cmd,
                    cwd: entry.cwd.clone(),
                    host: entry.host.clone(),
                    shell: entry.shell.clone(),
                    exit_code: entry.exit_code,
                    duration_ms: entry.duration_ms,
                    timestamp_ms: ts,
                };
                let encoded = serde_json::to_vec(&rec)
                    .map_err(|e| HistoryStoreError::Serialization(e.to_string()))?;
                records
                    .insert(id, encoded.as_slice())
                    .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
                by_time
                    .insert((ts, id), ())
                    .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
                inserted_count += 1;
            }

            let _ = prune_excess_in_txn(&mut records, &mut by_time, self.max_entries)?;
            if mark_imported {
                meta.insert(META_SHELL_IMPORTED_V1, &b"1"[..])
                    .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            }
            inserted_count
        };
        write_txn
            .commit()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        Ok((inserted, skipped))
    }

    /// Runs the idempotent first-run shell history import from `sources` iff not already marked
    /// imported in `redb`.
    pub fn run_first_run_import_from(
        &self,
        sources: &[(ShellHistoryKind, PathBuf)],
        policy: &HistoryPrivacyPolicy,
    ) -> Result<HistoryImportReport, HistoryStoreError> {
        if self.is_shell_history_imported()? {
            return Ok(HistoryImportReport::default());
        }
        let (entries, files_read) = import_shell_histories_from_paths(sources, None);
        let scanned = entries.len();
        let (imported, skipped) = self.insert_batch(&entries, policy, true)?;
        Ok(HistoryImportReport {
            performed: true,
            files_read,
            entries_scanned: scanned,
            entries_imported: imported,
            entries_skipped: skipped,
        })
    }

    /// Deletes a single record by its primary `id`. Returns `true` if a record was removed.
    pub fn delete_by_id(&self, id: u64) -> Result<bool, HistoryStoreError> {
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let removed = {
            let mut records = write_txn
                .open_table(RECORDS_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let mut by_time = write_txn
                .open_table(BY_TIME_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let prev = records
                .remove(id)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            if let Some(guard) = prev {
                if let Ok(rec) = serde_json::from_slice::<HistoryRecord>(guard.value()) {
                    let _ = by_time
                        .remove((rec.timestamp_ms, id))
                        .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
                }
                true
            } else {
                false
            }
        };
        write_txn
            .commit()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        Ok(removed)
    }

    /// Deletes ALL recorded commands while preserving the `shell_history_imported_v1` marker so
    /// clearing history never causes legacy shell history files to be re-imported on next launch.
    pub fn clear_all(&self) -> Result<usize, HistoryStoreError> {
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let cleared = {
            let mut records = write_txn
                .open_table(RECORDS_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let mut by_time = write_txn
                .open_table(BY_TIME_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let count = usize::try_from(
                records
                    .len()
                    .map_err(|e| HistoryStoreError::Database(e.to_string()))?,
            )
            .unwrap_or(usize::MAX);
            while records
                .pop_first()
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?
                .is_some()
            {}
            while by_time
                .pop_first()
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?
                .is_some()
            {}
            count
        };
        write_txn
            .commit()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        Ok(cleared)
    }

    /// Loads all persisted records ordered newest-first (`(timestamp_ms, id)` descending).
    pub fn load_all_newest_first(&self) -> Result<Vec<HistoryRecord>, HistoryStoreError> {
        self.load_newest(usize::MAX)
    }

    /// Loads up to `limit` newest records ordered newest-first.
    pub fn load_newest(&self, limit: usize) -> Result<Vec<HistoryRecord>, HistoryStoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let read_txn = self
            .db
            .begin_read()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let records_tbl = read_txn
            .open_table(RECORDS_TABLE)
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let by_time_tbl = read_txn
            .open_table(BY_TIME_TABLE)
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;

        let total = usize::try_from(
            records_tbl
                .len()
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?,
        )
        .unwrap_or(0);
        let mut out = Vec::with_capacity(total.min(limit));

        let range = by_time_tbl
            .range(..)
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        for item in range.rev() {
            if out.len() >= limit {
                break;
            }
            let (key_guard, ()) = match item {
                Ok((k, v)) => (k, v.value()),
                Err(err) => return Err(HistoryStoreError::Database(err.to_string())),
            };
            let (_, id) = key_guard.value();
            if let Some(val_guard) = records_tbl
                .get(id)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?
            {
                match serde_json::from_slice::<HistoryRecord>(val_guard.value()) {
                    Ok(rec) => out.push(rec),
                    Err(err) => {
                        tracing::warn!(
                            record_id = id,
                            error = %err,
                            "skipping unreadable history record in redb"
                        );
                    }
                }
            }
        }
        Ok(out)
    }

    /// Exports a bounded Cloud Sync snapshot containing up to `limit` (clamped to
    /// [`MAX_SYNC_HISTORY_RECORDS`]) newest records, defensively re-applying P1.5 secret redaction.
    pub fn export_sync_snapshot(
        &self,
        limit: usize,
        now_ms: i64,
    ) -> Result<HistorySyncSnapshot, HistoryStoreError> {
        let cap = limit.clamp(1, MAX_SYNC_HISTORY_RECORDS);
        let mut records = self.load_newest(cap)?;
        for rec in &mut records {
            rec.command = HistoryPrivacyPolicy::redact_command_mandatory(&rec.command);
        }
        Ok(HistorySyncSnapshot {
            schema_version: HISTORY_SYNC_SCHEMA_VERSION,
            exported_at_ms: now_ms.max(0),
            records,
        })
    }

    /// Idempotently merges a validated [`HistorySyncSnapshot`] into `redb`, deduplicating by
    /// [`HistoryRecord::dedup_key`], defensively redacting all incoming commands via P1.5
    /// `SecretRedactor`, and enforcing `self.max_entries`.
    pub fn merge_sync_snapshot(
        &self,
        snapshot: &HistorySyncSnapshot,
    ) -> Result<HistoryMergeStats, HistoryStoreError> {
        snapshot.validate()?;
        let incoming = snapshot.records.len();
        if incoming == 0 {
            return Ok(HistoryMergeStats::default());
        }

        let mut seen = self.load_dedup_keys()?;
        let write_txn = self
            .db
            .begin_write()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        let (inserted, deduplicated, pruned) = {
            let mut meta = write_txn
                .open_table(META_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let mut records = write_txn
                .open_table(RECORDS_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
            let mut by_time = write_txn
                .open_table(BY_TIME_TABLE)
                .map_err(|e| HistoryStoreError::Database(e.to_string()))?;

            let mut inserted = 0usize;
            let mut deduplicated = 0usize;

            for raw_rec in &snapshot.records {
                let redacted_cmd =
                    HistoryPrivacyPolicy::redact_command_mandatory(raw_rec.command.trim());
                if redacted_cmd.is_empty() {
                    continue;
                }
                let ts = raw_rec.timestamp_ms.max(0);
                let dedup = HistoryDedupKey {
                    timestamp_ms: ts,
                    command: redacted_cmd.clone(),
                    cwd: raw_rec.cwd.clone(),
                    host: raw_rec.host.clone(),
                    shell: raw_rec.shell.clone(),
                    exit_code: raw_rec.exit_code,
                };
                if !seen.insert(dedup) {
                    deduplicated += 1;
                    continue;
                }
                let id = allocate_next_id(&mut meta)?;
                let rec = HistoryRecord {
                    id,
                    command: redacted_cmd,
                    cwd: raw_rec.cwd.clone(),
                    host: raw_rec.host.clone(),
                    shell: raw_rec.shell.clone(),
                    exit_code: raw_rec.exit_code,
                    duration_ms: raw_rec.duration_ms,
                    timestamp_ms: ts,
                };
                let encoded = serde_json::to_vec(&rec)
                    .map_err(|e| HistoryStoreError::Serialization(e.to_string()))?;
                records
                    .insert(id, encoded.as_slice())
                    .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
                by_time
                    .insert((ts, id), ())
                    .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
                inserted += 1;
            }

            let pruned = prune_excess_in_txn(&mut records, &mut by_time, self.max_entries)?;
            (inserted, deduplicated, pruned)
        };
        write_txn
            .commit()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;

        Ok(HistoryMergeStats {
            incoming,
            inserted,
            deduplicated,
            pruned,
        })
    }

    fn load_dedup_keys(&self) -> Result<FxHashSet<HistoryDedupKey>, HistoryStoreError> {
        let existing = self.load_all_newest_first()?;
        let mut set = FxHashSet::with_capacity_and_hasher(existing.len(), FxBuildHasher);
        for rec in existing {
            set.insert(rec.dedup_key());
        }
        Ok(set)
    }
}

fn allocate_next_id(meta: &mut redb::Table<'_, &str, &[u8]>) -> Result<u64, HistoryStoreError> {
    let next = match meta
        .get(META_NEXT_ID)
        .map_err(|e| HistoryStoreError::Database(e.to_string()))?
    {
        Some(guard) => {
            let bytes = guard.value();
            if bytes.len() == 8 {
                let mut arr = [0u8; 8];
                arr.copy_from_slice(bytes);
                u64::from_le_bytes(arr)
            } else {
                1
            }
        }
        None => 1,
    };
    let following = next.saturating_add(1);
    let next_bytes = following.to_le_bytes();
    meta.insert(META_NEXT_ID, next_bytes.as_slice())
        .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
    Ok(next)
}

fn prune_excess_in_txn(
    records: &mut redb::Table<'_, u64, &[u8]>,
    by_time: &mut redb::Table<'_, (i64, u64), ()>,
    max_entries: usize,
) -> Result<usize, HistoryStoreError> {
    let current_len = usize::try_from(
        records
            .len()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?,
    )
    .unwrap_or(usize::MAX);
    if current_len <= max_entries {
        return Ok(0);
    }
    let to_prune = current_len - max_entries;
    let mut pruned = 0usize;
    while pruned < to_prune {
        let Some((key_guard, _)) = by_time
            .pop_first()
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?
        else {
            break;
        };
        let (_, id) = key_guard.value();
        let _ = records
            .remove(id)
            .map_err(|e| HistoryStoreError::Database(e.to_string()))?;
        pruned += 1;
    }
    Ok(pruned)
}

/// Startup options for [`HistoryService`].
#[derive(Clone, Debug)]
pub struct HistoryServiceConfig {
    pub db_path: PathBuf,
    pub max_entries: usize,
    pub policy: HistoryPrivacyPolicy,
    /// When `true`, performs the idempotent first-run shell history import in the background
    /// worker. Tests can pass `false` or explicit `custom_import_sources`.
    pub import_shell_history_on_first_run: bool,
    pub custom_import_sources: Option<Vec<(ShellHistoryKind, PathBuf)>>,
}

impl HistoryServiceConfig {
    #[must_use]
    pub fn new(db_path: PathBuf, max_entries: usize, policy: HistoryPrivacyPolicy) -> Self {
        Self {
            db_path,
            max_entries: max_entries.clamp(MIN_HISTORY_ENTRIES, MAX_HISTORY_ENTRIES),
            policy,
            import_shell_history_on_first_run: true,
            custom_import_sources: None,
        }
    }
}

enum WorkerCommand {
    Record(NewHistoryEntry),
    Delete {
        id: u64,
        reply: oneshot::Sender<Result<bool, HistoryStoreError>>,
    },
    Clear {
        reply: oneshot::Sender<Result<usize, HistoryStoreError>>,
    },
    UpdateSettings {
        policy: HistoryPrivacyPolicy,
        max_entries: usize,
    },
    ExportSync {
        limit: usize,
        now_ms: i64,
        reply: oneshot::Sender<Result<HistorySyncSnapshot, HistoryStoreError>>,
    },
    MergeSync {
        snapshot: HistorySyncSnapshot,
        reply: oneshot::Sender<Result<HistoryMergeStats, HistoryStoreError>>,
    },
    Flush {
        reply: oneshot::Sender<()>,
    },
}

/// Non-blocking, thread-safe Pawsh command history service shared across `pawsh-app`,
/// `pawsh-plugin-intellisense`, and `pawsh-plugin-cloud-sync`.
///
/// All `redb` open/read/write I/O runs strictly on a dedicated background Tokio blocking task,
/// while UI ghost-text and Ctrl+R queries read a lock-free/short-lock in-memory snapshot.
pub struct HistoryService {
    tx: Option<mpsc::Sender<WorkerCommand>>,
    cache: Arc<RwLock<Vec<HistoryRecord>>>,
    policy: Arc<RwLock<HistoryPrivacyPolicy>>,
    revision: Arc<AtomicU64>,
    ready: Arc<AtomicBool>,
    next_mem_id: AtomicU64,
    ready_notify: Arc<Notify>,
    change_notify: Arc<Notify>,
}

impl std::fmt::Debug for HistoryService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryService")
            .field("cached_records", &self.cache.read().len())
            .field("revision", &self.revision.load(Ordering::Acquire))
            .field("ready", &self.ready.load(Ordering::Acquire))
            .finish_non_exhaustive()
    }
}

impl HistoryService {
    /// Starts the non-blocking background history worker on `runtime`.
    ///
    /// Returns immediately without touching disk on the caller (UI) thread.
    #[must_use]
    pub fn start(config: HistoryServiceConfig, runtime: &tokio::runtime::Handle) -> Arc<Self> {
        let (tx, rx) = mpsc::channel::<WorkerCommand>(WORKER_CHANNEL_CAPACITY);
        let cache = Arc::new(RwLock::new(Vec::new()));
        let policy = Arc::new(RwLock::new(config.policy.clone()));
        let revision = Arc::new(AtomicU64::new(0));
        let ready = Arc::new(AtomicBool::new(false));
        let ready_notify = Arc::new(Notify::new());
        let change_notify = Arc::new(Notify::new());

        let svc = Arc::new(Self {
            tx: Some(tx),
            cache: Arc::clone(&cache),
            policy: Arc::clone(&policy),
            revision: Arc::clone(&revision),
            ready: Arc::clone(&ready),
            next_mem_id: AtomicU64::new(1),
            ready_notify: Arc::clone(&ready_notify),
            change_notify: Arc::clone(&change_notify),
        });

        runtime.spawn_blocking(move || {
            run_history_worker(
                config,
                rx,
                &cache,
                &revision,
                &ready,
                &ready_notify,
                &change_notify,
            );
        });

        svc
    }

    /// Creates an in-memory-only [`HistoryService`] with zero disk I/O or background threads,
    /// useful in headless UI tests that don't need a temporary filesystem database.
    #[must_use]
    pub fn in_memory_seeded(records: Vec<HistoryRecord>) -> Arc<Self> {
        let mut sorted = records;
        sorted.sort_unstable_by(|a, b| {
            b.timestamp_ms
                .cmp(&a.timestamp_ms)
                .then_with(|| b.id.cmp(&a.id))
        });
        let next_id = sorted
            .iter()
            .map(|r| r.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let cache = Arc::new(RwLock::new(sorted));
        let policy = Arc::new(RwLock::new(HistoryPrivacyPolicy::default()));
        let revision = Arc::new(AtomicU64::new(1));
        let ready = Arc::new(AtomicBool::new(true));
        let ready_notify = Arc::new(Notify::new());
        let change_notify = Arc::new(Notify::new());

        Arc::new(Self {
            tx: None,
            cache,
            policy,
            revision,
            ready,
            next_mem_id: AtomicU64::new(next_id),
            ready_notify,
            change_notify,
        })
    }

    /// Current monotonically increasing revision bumped whenever cached history changes.
    #[inline]
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Returns `true` once initial `redb` open + first-run shell history import have finished.
    #[inline]
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    /// Returns the number of cached history entries currently available in memory.
    #[inline]
    #[must_use]
    pub fn cached_len(&self) -> usize {
        self.cache.read().len()
    }

    /// Returns a [`Notify`] handle woken whenever cached records change.
    #[inline]
    #[must_use]
    pub fn change_notify(&self) -> Arc<Notify> {
        Arc::clone(&self.change_notify)
    }

    /// Returns `true` when this service runs purely in memory (without a background `redb` worker).
    #[inline]
    #[must_use]
    pub fn is_in_memory(&self) -> bool {
        self.tx.is_none()
    }

    /// Waits until initial startup DB load and first-run import have completed.
    ///
    /// Pins and enables the `Notify` waiter BEFORE checking `is_ready()` so a concurrent
    /// `ready.store(true, Release); ready_notify.notify_waiters();` on the background worker
    /// can never cause a lost-wakeup hang.
    pub async fn wait_ready(&self) {
        if self.is_ready() {
            return;
        }
        let notified = self.ready_notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if self.is_ready() {
            return;
        }
        notified.await;
    }

    /// Enqueues a newly completed command for background persistence without blocking the UI thread.
    ///
    /// Returns `false` if the command was immediately filtered out by privacy policy or the worker
    /// channel was full/closed.
    pub fn record_async(&self, entry: NewHistoryEntry) -> bool {
        // Fast-path privacy check so skipped/empty entries don't consume channel slots.
        let sanitized = {
            let guard = self.policy.read();
            guard.prepare_command(&entry)
        };
        let Some(sanitized_cmd) = sanitized else {
            return false;
        };
        if let Some(ref tx) = self.tx {
            match tx.try_send(WorkerCommand::Record(entry)) {
                Ok(()) => true,
                Err(err) => {
                    tracing::warn!(error = %err, "failed to enqueue command history record");
                    false
                }
            }
        } else {
            let id = self.next_mem_id.fetch_add(1, Ordering::AcqRel);
            let rec = HistoryRecord {
                id,
                command: sanitized_cmd,
                cwd: entry.cwd,
                host: entry.host,
                shell: entry.shell,
                exit_code: entry.exit_code,
                duration_ms: entry.duration_ms,
                timestamp_ms: entry.timestamp_ms.max(0),
            };
            let mut guard = self.cache.write();
            insert_record_newest_first(&mut guard, rec, DEFAULT_MAX_HISTORY_ENTRIES);
            drop(guard);
            self.revision.fetch_add(1, Ordering::AcqRel);
            self.change_notify.notify_waiters();
            true
        }
    }

    /// Updates privacy policy and retention cap asynchronously without blocking the UI thread.
    pub fn update_settings_async(&self, policy: HistoryPrivacyPolicy, max_entries: usize) {
        *self.policy.write() = policy.clone();
        let clamped = max_entries.clamp(MIN_HISTORY_ENTRIES, MAX_HISTORY_ENTRIES);
        if let Some(ref tx) = self.tx {
            if let Err(err) = tx.try_send(WorkerCommand::UpdateSettings {
                policy,
                max_entries: clamped,
            }) {
                tracing::warn!(error = %err, "failed to enqueue history settings update");
            }
        } else {
            let mut guard = self.cache.write();
            if guard.len() > clamped {
                guard.truncate(clamped);
                self.revision.fetch_add(1, Ordering::AcqRel);
                self.change_notify.notify_waiters();
            }
        }
    }

    /// Computes a fish-style inline ghost text suggestion strictly from the in-memory cache
    /// (zero disk I/O).
    #[must_use]
    pub fn ghost_suggestion(&self, ctx: &GhostTextContext<'_>) -> Option<GhostSuggestion> {
        let guard = self.cache.read();
        compute_ghost_suggestion(&guard, ctx)
    }

    /// Runs a Ctrl+R fuzzy search strictly against the in-memory cache (zero disk I/O).
    #[must_use]
    pub fn search(&self, query: &str, filter: &HistoryFilter, limit: usize) -> Vec<HistoryMatch> {
        let guard = self.cache.read();
        search_history(&guard, query, filter, limit)
    }

    /// Returns a cloned snapshot of up to `limit` newest cached records (zero disk I/O),
    /// allowing plugins such as `pawsh.intellisense` to read Pawsh's unified history cleanly.
    #[must_use]
    pub fn recent_records(&self, limit: usize) -> Vec<HistoryRecord> {
        let guard = self.cache.read();
        guard.iter().take(limit).cloned().collect()
    }

    /// Deletes a single entry by `id` from `redb` and the in-memory cache asynchronously.
    pub async fn delete_entry(&self, id: u64) -> Result<bool, HistoryStoreError> {
        let Some(ref tx) = self.tx else {
            let mut guard = self.cache.write();
            let before = guard.len();
            guard.retain(|r| r.id != id);
            let removed = guard.len() != before;
            if removed {
                self.revision.fetch_add(1, Ordering::AcqRel);
                self.change_notify.notify_waiters();
            }
            return Ok(removed);
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(WorkerCommand::Delete {
            id,
            reply: reply_tx,
        })
        .await
        .map_err(|_| HistoryStoreError::WorkerClosed)?;
        reply_rx
            .await
            .map_err(|_| HistoryStoreError::WorkerClosed)?
    }

    /// Synchronously deletes a single entry from a pure in-memory [`HistoryService`] (returns
    /// `Err(HistoryStoreError::WorkerClosed)` if called on a disk-backed service — use
    /// [`Self::delete_entry`] for async disk deletion).
    pub fn delete_entry_in_memory(&self, id: u64) -> Result<bool, HistoryStoreError> {
        if self.tx.is_some() {
            return Err(HistoryStoreError::WorkerClosed);
        }
        let mut guard = self.cache.write();
        let before = guard.len();
        guard.retain(|r| r.id != id);
        let removed = guard.len() != before;
        if removed {
            self.revision.fetch_add(1, Ordering::AcqRel);
            self.change_notify.notify_waiters();
        }
        Ok(removed)
    }

    /// Fire-and-forget delete variant for synchronous callers (mutates in-memory store directly
    /// when in-memory, or delegates to the background `redb` worker which updates the cache only
    /// on commit and logs/reconciles on error).
    pub fn delete_entry_async(&self, id: u64) {
        if let Some(ref tx) = self.tx {
            let (reply_tx, _reply_rx) = oneshot::channel();
            if let Err(err) = tx.try_send(WorkerCommand::Delete {
                id,
                reply: reply_tx,
            }) {
                tracing::warn!(id, error = %err, "failed to enqueue history entry deletion");
            }
        } else {
            let _ = self.delete_entry_in_memory(id);
        }
    }

    /// Synchronously clears all entries from a pure in-memory [`HistoryService`] (returns
    /// `Err(HistoryStoreError::WorkerClosed)` if called on a disk-backed service — use
    /// [`Self::clear_all`] for async disk clear).
    pub fn clear_all_in_memory(&self) -> Result<usize, HistoryStoreError> {
        if self.tx.is_some() {
            return Err(HistoryStoreError::WorkerClosed);
        }
        let mut guard = self.cache.write();
        let cleared = guard.len();
        if cleared > 0 {
            guard.clear();
            self.revision.fetch_add(1, Ordering::AcqRel);
            self.change_notify.notify_waiters();
        }
        Ok(cleared)
    }

    /// Clears all command history from `redb` and the in-memory cache asynchronously.
    pub async fn clear_all(&self) -> Result<usize, HistoryStoreError> {
        let Some(ref tx) = self.tx else {
            return self.clear_all_in_memory();
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(WorkerCommand::Clear { reply: reply_tx })
            .await
            .map_err(|_| HistoryStoreError::WorkerClosed)?;
        reply_rx
            .await
            .map_err(|_| HistoryStoreError::WorkerClosed)?
    }

    /// Fire-and-forget clear variant for synchronous callers (mutates in-memory store directly
    /// when in-memory, or delegates to the background `redb` worker which updates the cache only
    /// on commit and logs/reconciles on error).
    pub fn clear_all_async(&self) {
        if let Some(ref tx) = self.tx {
            let (reply_tx, _reply_rx) = oneshot::channel();
            if let Err(err) = tx.try_send(WorkerCommand::Clear { reply: reply_tx }) {
                tracing::warn!(error = %err, "failed to enqueue clear history command");
            }
        } else {
            let _ = self.clear_all_in_memory();
        }
    }

    /// Exports a bounded snapshot from `redb` on the background worker for encrypted Cloud Sync.
    pub async fn export_sync_snapshot(
        &self,
        limit: usize,
        now_ms: i64,
    ) -> Result<HistorySyncSnapshot, HistoryStoreError> {
        let Some(ref tx) = self.tx else {
            let cap = limit.clamp(1, MAX_SYNC_HISTORY_RECORDS);
            let mut records = self.recent_records(cap);
            for rec in &mut records {
                rec.command = HistoryPrivacyPolicy::redact_command_mandatory(&rec.command);
            }
            return Ok(HistorySyncSnapshot {
                schema_version: HISTORY_SYNC_SCHEMA_VERSION,
                exported_at_ms: now_ms.max(0),
                records,
            });
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(WorkerCommand::ExportSync {
            limit,
            now_ms,
            reply: reply_tx,
        })
        .await
        .map_err(|_| HistoryStoreError::WorkerClosed)?;
        reply_rx
            .await
            .map_err(|_| HistoryStoreError::WorkerClosed)?
    }

    /// Idempotently merges a pulled Cloud Sync history snapshot into `redb` and refreshes the
    /// in-memory cache.
    pub async fn merge_sync_snapshot(
        &self,
        snapshot: HistorySyncSnapshot,
    ) -> Result<HistoryMergeStats, HistoryStoreError> {
        let Some(ref tx) = self.tx else {
            snapshot.validate()?;
            let incoming = snapshot.records.len();
            let mut guard = self.cache.write();
            let mut seen: FxHashSet<HistoryDedupKey> =
                guard.iter().map(HistoryRecord::dedup_key).collect();
            let mut inserted = 0usize;
            let mut deduplicated = 0usize;
            for raw_rec in &snapshot.records {
                let redacted_cmd =
                    HistoryPrivacyPolicy::redact_command_mandatory(raw_rec.command.trim());
                if redacted_cmd.is_empty() {
                    continue;
                }
                let ts = raw_rec.timestamp_ms.max(0);
                let dedup = HistoryDedupKey {
                    timestamp_ms: ts,
                    command: redacted_cmd.clone(),
                    cwd: raw_rec.cwd.clone(),
                    host: raw_rec.host.clone(),
                    shell: raw_rec.shell.clone(),
                    exit_code: raw_rec.exit_code,
                };
                if !seen.insert(dedup) {
                    deduplicated += 1;
                    continue;
                }
                let id = self.next_mem_id.fetch_add(1, Ordering::AcqRel);
                insert_record_newest_first(
                    &mut guard,
                    HistoryRecord {
                        id,
                        command: redacted_cmd,
                        cwd: raw_rec.cwd.clone(),
                        host: raw_rec.host.clone(),
                        shell: raw_rec.shell.clone(),
                        exit_code: raw_rec.exit_code,
                        duration_ms: raw_rec.duration_ms,
                        timestamp_ms: ts,
                    },
                    DEFAULT_MAX_HISTORY_ENTRIES,
                );
                inserted += 1;
            }
            drop(guard);
            if inserted > 0 {
                self.revision.fetch_add(1, Ordering::AcqRel);
                self.change_notify.notify_waiters();
            }
            return Ok(HistoryMergeStats {
                incoming,
                inserted,
                deduplicated,
                pruned: 0,
            });
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(WorkerCommand::MergeSync {
            snapshot,
            reply: reply_tx,
        })
        .await
        .map_err(|_| HistoryStoreError::WorkerClosed)?;
        reply_rx
            .await
            .map_err(|_| HistoryStoreError::WorkerClosed)?
    }

    /// Waits until all previously enqueued commands have been committed to `redb` and reflected
    /// in the in-memory cache.
    pub async fn flush(&self) -> Result<(), HistoryStoreError> {
        let Some(ref tx) = self.tx else {
            return Ok(());
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        tx.send(WorkerCommand::Flush { reply: reply_tx })
            .await
            .map_err(|_| HistoryStoreError::WorkerClosed)?;
        reply_rx.await.map_err(|_| HistoryStoreError::WorkerClosed)
    }
}

fn run_history_worker(
    config: HistoryServiceConfig,
    mut rx: mpsc::Receiver<WorkerCommand>,
    cache: &Arc<RwLock<Vec<HistoryRecord>>>,
    revision: &Arc<AtomicU64>,
    ready: &Arc<AtomicBool>,
    ready_notify: &Arc<Notify>,
    change_notify: &Arc<Notify>,
) {
    let mut policy = config.policy;
    let mut db = match HistoryDatabase::open(&config.db_path, config.max_entries) {
        Ok(db) => db,
        Err(err) => {
            tracing::error!(
                path = %config.db_path.display(),
                error = %err,
                "failed to open pawsh history redb database; command history disabled for this session"
            );
            ready.store(true, Ordering::Release);
            ready_notify.notify_waiters();
            return;
        }
    };

    // Perform idempotent first-run shell history import if not previously completed.
    if config.import_shell_history_on_first_run {
        let sources = config
            .custom_import_sources
            .unwrap_or_else(discover_shell_history_paths);
        match db.run_first_run_import_from(&sources, &policy) {
            Ok(report) if report.performed => {
                tracing::info!(
                    files_read = report.files_read,
                    scanned = report.entries_scanned,
                    imported = report.entries_imported,
                    skipped = report.entries_skipped,
                    "completed first-run shell history import into redb"
                );
            }
            Ok(_) => {}
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "first-run shell history import encountered an error; continuing with existing store"
                );
            }
        }
    }

    // Seed in-memory search/ghost-text cache from redb.
    match db.load_all_newest_first() {
        Ok(records) => {
            *cache.write() = records;
            revision.fetch_add(1, Ordering::AcqRel);
            change_notify.notify_waiters();
        }
        Err(err) => {
            tracing::warn!(error = %err, "failed to load initial command history cache");
        }
    }

    ready.store(true, Ordering::Release);
    ready_notify.notify_waiters();

    while let Some(cmd) = rx.blocking_recv() {
        match cmd {
            WorkerCommand::Record(entry) => match db.insert_entry(&entry, &policy) {
                Ok(Some(rec)) => {
                    let max_entries = db.max_entries();
                    let mut guard = cache.write();
                    insert_record_newest_first(&mut guard, rec, max_entries);
                    drop(guard);
                    revision.fetch_add(1, Ordering::AcqRel);
                    change_notify.notify_waiters();
                }
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "failed to persist command history record");
                }
            },
            WorkerCommand::Delete { id, reply } => {
                let res = db.delete_by_id(id);
                match &res {
                    Ok(true) => {
                        let mut guard = cache.write();
                        guard.retain(|r| r.id != id);
                        drop(guard);
                        revision.fetch_add(1, Ordering::AcqRel);
                        change_notify.notify_waiters();
                    }
                    Ok(false) => {}
                    Err(err) => {
                        tracing::warn!(
                            id,
                            error = %err,
                            "failed to delete command history entry from redb; reconciling cache"
                        );
                        if let Ok(records) = db.load_all_newest_first() {
                            *cache.write() = records;
                            revision.fetch_add(1, Ordering::AcqRel);
                            change_notify.notify_waiters();
                        }
                    }
                }
                let _ = reply.send(res);
            }
            WorkerCommand::Clear { reply } => {
                let res = db.clear_all();
                match &res {
                    Ok(_) => {
                        cache.write().clear();
                        revision.fetch_add(1, Ordering::AcqRel);
                        change_notify.notify_waiters();
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "failed to clear command history in redb; reconciling cache"
                        );
                        if let Ok(records) = db.load_all_newest_first() {
                            *cache.write() = records;
                            revision.fetch_add(1, Ordering::AcqRel);
                            change_notify.notify_waiters();
                        }
                    }
                }
                let _ = reply.send(res);
            }
            WorkerCommand::UpdateSettings {
                policy: next_policy,
                max_entries,
            } => {
                policy = next_policy;
                match db.set_max_entries(max_entries) {
                    Ok(pruned) if pruned > 0 => {
                        if let Ok(records) = db.load_all_newest_first() {
                            *cache.write() = records;
                            revision.fetch_add(1, Ordering::AcqRel);
                            change_notify.notify_waiters();
                        }
                    }
                    Ok(_) => {}
                    Err(err) => {
                        tracing::warn!(error = %err, "failed to enforce updated history retention cap");
                    }
                }
            }
            WorkerCommand::ExportSync {
                limit,
                now_ms,
                reply,
            } => {
                let res = db.export_sync_snapshot(limit, now_ms);
                let _ = reply.send(res);
            }
            WorkerCommand::MergeSync { snapshot, reply } => {
                let res = db.merge_sync_snapshot(&snapshot);
                if res.is_ok()
                    && let Ok(records) = db.load_all_newest_first()
                {
                    *cache.write() = records;
                    revision.fetch_add(1, Ordering::AcqRel);
                    change_notify.notify_waiters();
                }
                let _ = reply.send(res);
            }
            WorkerCommand::Flush { reply } => {
                let _ = reply.send(());
            }
        }
    }
}

fn insert_record_newest_first(
    cache: &mut Vec<HistoryRecord>,
    rec: HistoryRecord,
    max_entries: usize,
) {
    let key = (rec.timestamp_ms, rec.id);
    // Fast path: almost all live commands arrive strictly newest-first.
    if cache
        .first()
        .is_none_or(|head| key >= (head.timestamp_ms, head.id))
    {
        cache.insert(0, rec);
    } else {
        let pos = cache.partition_point(|r| (r.timestamp_ms, r.id) > key);
        cache.insert(pos, rec);
    }
    if cache.len() > max_entries {
        cache.truncate(max_entries);
    }
}

/// Convenience helper constructing a default [`HistoryServiceConfig`] targeting
/// `<config_root>/history.redb`.
#[must_use]
pub fn default_history_db_path(config_root: &Path) -> PathBuf {
    config_root.join(crate::history::HISTORY_DB_FILENAME)
}

/// Returns `DEFAULT_MAX_HISTORY_ENTRIES` clamped cleanly into `[MIN_HISTORY_ENTRIES, MAX_HISTORY_ENTRIES]`.
#[inline]
#[must_use]
pub const fn clamp_max_history_entries(value: usize) -> usize {
    if value < MIN_HISTORY_ENTRIES {
        MIN_HISTORY_ENTRIES
    } else if value > MAX_HISTORY_ENTRIES {
        MAX_HISTORY_ENTRIES
    } else {
        value
    }
}

/// Returns the default maximum entry retention cap ([`DEFAULT_MAX_HISTORY_ENTRIES`]).
#[inline]
#[must_use]
pub const fn default_max_history_entries() -> usize {
    DEFAULT_MAX_HISTORY_ENTRIES
}
