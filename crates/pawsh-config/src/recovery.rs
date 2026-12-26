//! Configuration parse-failure backup, retention pruning, TOML line/column extraction,
//! and read-only recovery state for `config.toml`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Filename prefix for preserved broken `config.toml` backups inside the config directory.
pub const CONFIG_BACKUP_PREFIX: &str = "config.toml.broken-";

/// Maximum number of `config.toml.broken-*` backups retained in the config directory.
pub const MAX_BROKEN_CONFIG_BACKUPS: usize = 5;

/// Diagnostic state captured when `config.toml` fails to read or parse, placing
/// [`crate::ConfigStore`] into read-only recovery mode until the user reloads a valid file
/// or explicitly resets to defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigRecoveryState {
    /// Path to the original `config.toml` file that failed to load.
    pub config_path: PathBuf,
    /// Path to the preserved timestamped backup (`config.toml.broken-<UTC>`), if created.
    pub backup_path: Option<PathBuf>,
    /// Concise single-line human-readable error message.
    pub error_message: String,
    /// 1-indexed line number extracted from the TOML/UTF-8 error offset, when available.
    pub error_line: Option<usize>,
    /// 1-indexed character column extracted from the TOML/UTF-8 error offset, when available.
    pub error_column: Option<usize>,
}

impl ConfigRecoveryState {
    /// Returns the backup filename (e.g. `"config.toml.broken-20261226-120105"`), if present.
    #[must_use]
    pub fn backup_file_name(&self) -> Option<&str> {
        self.backup_path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(std::ffi::OsStr::to_str)
    }

    /// Returns the original configuration filename (defaults to `"config.toml"`).
    #[must_use]
    pub fn config_file_name(&self) -> &str {
        self.config_path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or("config.toml")
    }

    /// Returns the 1-indexed `(line, column)` location when both coordinates are known.
    #[must_use]
    pub const fn location(&self) -> Option<(usize, usize)> {
        match (self.error_line, self.error_column) {
            (Some(line), Some(col)) => Some((line, col)),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
struct RecoverySlot {
    state: Option<ConfigRecoveryState>,
    last_backed_up_hash: Option<[u8; 32]>,
}

/// Thread-safe shared recovery state holder embedded in [`crate::ConfigStore`].
#[derive(Clone, Debug, Default)]
pub(crate) struct RecoveryTracker {
    slot: Arc<Mutex<RecoverySlot>>,
}

impl RecoveryTracker {
    fn lock_slot(&self) -> std::sync::MutexGuard<'_, RecoverySlot> {
        match self.slot.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    pub(crate) fn state(&self) -> Option<ConfigRecoveryState> {
        self.lock_slot().state.clone()
    }

    pub(crate) fn is_active(&self) -> bool {
        self.lock_slot().state.is_some()
    }

    pub(crate) fn clear(&self) {
        let mut slot = self.lock_slot();
        slot.state = None;
        slot.last_backed_up_hash = None;
    }

    pub(crate) fn enter_from_bytes(
        &self,
        root_dir: &Path,
        config_path: &Path,
        raw_bytes: &[u8],
        digest: [u8; 32],
        detail: (String, Option<usize>, Option<usize>),
    ) -> ConfigRecoveryState {
        let (error_message, error_line, error_column) = detail;
        let existing_backup = {
            let slot = self.lock_slot();
            if slot.last_backed_up_hash == Some(digest) {
                slot.state
                    .as_ref()
                    .and_then(|s| s.backup_path.as_ref())
                    .filter(|p| p.exists())
                    .cloned()
            } else {
                None
            }
        };

        let backup_path = if let Some(existing) = existing_backup {
            Some(existing)
        } else {
            match backup_broken_config_bytes(root_dir, raw_bytes, SystemTime::now()) {
                Ok(path) => Some(path),
                Err(err) => {
                    tracing::error!(
                        path = %config_path.display(),
                        %err,
                        "failed to write broken config.toml backup"
                    );
                    None
                }
            }
        };

        let state = ConfigRecoveryState {
            config_path: config_path.to_path_buf(),
            backup_path,
            error_message,
            error_line,
            error_column,
        };

        let mut slot = self.lock_slot();
        slot.last_backed_up_hash = state.backup_path.as_ref().map(|_| digest);
        slot.state = Some(state.clone());
        state
    }

    pub(crate) fn enter_without_bytes(
        &self,
        config_path: &Path,
        error_message: String,
    ) -> ConfigRecoveryState {
        let mut slot = self.lock_slot();
        let existing_backup = slot
            .state
            .as_ref()
            .and_then(|s| s.backup_path.as_ref())
            .filter(|p| p.exists())
            .cloned();
        let state = ConfigRecoveryState {
            config_path: config_path.to_path_buf(),
            backup_path: existing_backup,
            error_message,
            error_line: None,
            error_column: None,
        };
        slot.state = Some(state.clone());
        state
    }
}

/// Converts a byte offset within `source` into 1-indexed `(line, column)` coordinates,
/// measuring columns in Unicode scalar values (`char`s) to match `toml::de::Error`.
#[must_use]
pub fn byte_offset_to_line_col(source: &str, byte_offset: usize) -> (usize, usize) {
    let mut clamped = byte_offset.min(source.len());
    while clamped > 0 && !source.is_char_boundary(clamped) {
        clamped -= 1;
    }

    let prefix = &source.as_bytes()[..clamped];
    let mut line = 1usize;
    let mut line_start = 0usize;
    for (idx, &byte) in prefix.iter().enumerate() {
        if byte == b'\n' {
            line += 1;
            line_start = idx + 1;
        }
    }

    let line_slice = &source[line_start..clamped];
    let column = line_slice.chars().count() + 1;
    (line, column)
}

/// Extracts a concise single-line message and 1-indexed `(line, column)` coordinates from a
/// [`toml::de::Error`] against its original TOML `source`.
#[must_use]
pub fn extract_toml_error_details(
    source: &str,
    err: &toml::de::Error,
) -> (String, Option<usize>, Option<usize>) {
    let span = err.span();
    let location = span
        .as_ref()
        .map(|range| byte_offset_to_line_col(source, range.start));

    let raw_msg = err.message().trim();
    let message = if span.is_some() && !raw_msg.is_empty() {
        collapse_whitespace_lines(raw_msg)
    } else {
        let rendered = collapse_whitespace_lines(&err.to_string());
        if rendered.is_empty() {
            if raw_msg.is_empty() {
                "invalid TOML syntax".to_string()
            } else {
                collapse_whitespace_lines(raw_msg)
            }
        } else {
            rendered
        }
    };

    (
        message,
        location.map(|(line, _)| line),
        location.map(|(_, col)| col),
    )
}

/// Extracts a concise message and 1-indexed `(line, column)` coordinates from a UTF-8 decoding
/// failure on raw `config.toml` bytes.
#[must_use]
pub fn extract_utf8_error_details(
    bytes: &[u8],
    err: &std::str::Utf8Error,
) -> (String, Option<usize>, Option<usize>) {
    let valid_end = err.valid_up_to().min(bytes.len());
    let location = std::str::from_utf8(&bytes[..valid_end])
        .ok()
        .map(|valid_prefix| byte_offset_to_line_col(valid_prefix, valid_prefix.len()));
    (
        format!("invalid UTF-8: {err}"),
        location.map(|(line, _)| line),
        location.map(|(_, col)| col),
    )
}

fn collapse_whitespace_lines(raw: &str) -> String {
    let mut out = String::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(trimmed);
    }
    out
}

/// Returns all `config.toml.broken-*` regular files in `config_dir`, sorted chronologically
/// oldest-to-newest by their UTC timestamp filename.
pub fn list_broken_config_backups(config_dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(config_dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };

    let mut backups: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        if !file_name.starts_with(CONFIG_BACKUP_PREFIX) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_file() {
            backups.push((file_name, entry.path()));
        }
    }

    backups.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(backups.into_iter().map(|(_, path)| path).collect())
}

/// Removes the oldest `config.toml.broken-*` backups in `config_dir` so at most `max_keep`
/// remain. Returns the number of pruned files.
pub fn prune_broken_config_backups(config_dir: &Path, max_keep: usize) -> io::Result<usize> {
    let backups = list_broken_config_backups(config_dir)?;
    if backups.len() <= max_keep {
        return Ok(0);
    }

    let remove_count = backups.len() - max_keep;
    let mut removed = 0usize;
    for stale in backups.into_iter().take(remove_count) {
        match fs::remove_file(&stale) {
            Ok(()) => {
                removed += 1;
                tracing::debug!(
                    path = %stale.display(),
                    "pruned old broken config.toml backup"
                );
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::warn!(
                    path = %stale.display(),
                    %err,
                    "failed to prune old broken config.toml backup"
                );
            }
        }
    }
    Ok(removed)
}

/// Atomically writes `raw_bytes` to `config.toml.broken-<UTC timestamp>` inside `config_dir`
/// using [`pawsh_core::fs::atomic_write`] and [`pawsh_core::time::format_utc_timestamp_compact`],
/// then prunes older backups to keep at most [`MAX_BROKEN_CONFIG_BACKUPS`].
pub fn backup_broken_config_bytes(
    config_dir: &Path,
    raw_bytes: &[u8],
    now: SystemTime,
) -> io::Result<PathBuf> {
    let ts = pawsh_core::time::format_utc_timestamp_compact(now);
    let backup_path = next_available_backup_path(config_dir, &ts);
    pawsh_core::fs::atomic_write(&backup_path, raw_bytes)?;

    if let Err(err) = prune_broken_config_backups(config_dir, MAX_BROKEN_CONFIG_BACKUPS) {
        tracing::warn!(
            dir = %config_dir.display(),
            %err,
            "failed to prune broken config backups after creating backup"
        );
    }

    tracing::warn!(
        backup = %backup_path.display(),
        bytes = raw_bytes.len(),
        "saved backup of broken config.toml"
    );
    Ok(backup_path)
}

fn next_available_backup_path(config_dir: &Path, utc_stamp: &str) -> PathBuf {
    let base_name = format!("{CONFIG_BACKUP_PREFIX}{utc_stamp}");
    let suffix_prefix = format!("{base_name}-");
    let mut highest_seq: Option<u32> = None;

    if let Ok(entries) = fs::read_dir(config_dir) {
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name == base_name {
                highest_seq.get_or_insert(0);
            } else if let Some(rest) = name.strip_prefix(&suffix_prefix)
                && let Ok(seq) = rest.parse::<u32>()
            {
                highest_seq = Some(highest_seq.map_or(seq, |cur| cur.max(seq)));
            }
        }
    }

    let Some(max_seq) = highest_seq else {
        return config_dir.join(&base_name);
    };
    for seq in max_seq.saturating_add(1)..=9_999 {
        let candidate = config_dir.join(format!("{base_name}-{seq:04}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    let nanos = pawsh_core::time::unix_epoch_ms();
    config_dir.join(format!("{base_name}-{nanos}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_config::AppConfig;
    use std::time::{Duration, UNIX_EPOCH};
    use tempfile::TempDir;

    #[test]
    fn byte_offset_to_line_col_handles_multiline_utf8_crlf_and_eof() {
        assert_eq!(byte_offset_to_line_col("", 0), (1, 1));
        assert_eq!(byte_offset_to_line_col("abc", 0), (1, 1));
        assert_eq!(byte_offset_to_line_col("abc", 2), (1, 3));
        assert_eq!(byte_offset_to_line_col("abc", 3), (1, 4));
        assert_eq!(byte_offset_to_line_col("abc", 99), (1, 4));

        let multiline = "[terminal]\nfont_size = \"oops\"\n";
        let quote_offset = multiline.find('"').expect("quote offset");
        assert_eq!(byte_offset_to_line_col(multiline, quote_offset), (2, 13));

        let crlf = "[terminal]\r\nfont_size = 14\r\n";
        let key_offset = crlf.find("font_size").expect("key offset");
        assert_eq!(byte_offset_to_line_col(crlf, key_offset), (2, 1));

        // Multibyte UTF-8 characters count as single columns, and mid-char offsets clamp safely.
        let utf8 = "# 注释\n键 = [\n";
        let bracket = utf8.find('[').expect("bracket offset");
        assert_eq!(byte_offset_to_line_col(utf8, bracket), (2, 5));
        let mid_cjk = utf8.find('键').expect("cjk offset") + 1;
        assert_eq!(byte_offset_to_line_col(utf8, mid_cjk), (2, 1));
    }

    #[test]
    fn extract_toml_error_details_reports_line_and_column_for_syntax_and_type_errors() {
        let syntax_src = "[terminal]\nfont_size = 14.0\nbroken = [[\n";
        let syntax_err = toml::from_str::<toml::Table>(syntax_src).unwrap_err();
        let (msg, line, col) = extract_toml_error_details(syntax_src, &syntax_err);
        assert_ne!(msg, "");
        assert_eq!(line, Some(3));
        assert!(
            col.is_some_and(|c| c >= 10),
            "expected col >= 10, got {col:?}"
        );

        let type_src = "[terminal]\nfont_size = \"not-a-number\"\n";
        let type_err = toml::from_str::<AppConfig>(type_src).unwrap_err();
        let (type_msg, type_line, type_col) = extract_toml_error_details(type_src, &type_err);
        assert!(
            type_msg.contains("invalid type") || type_msg.contains("expected"),
            "unexpected type error message: {type_msg}"
        );
        assert_eq!(type_line, Some(2));
        assert_eq!(type_col, Some(13));
    }

    #[test]
    fn extract_utf8_error_details_reports_line_and_column() {
        let mut bytes = b"[terminal]\nfont = ".to_vec();
        bytes.extend_from_slice(&[0xFF, 0xFE, b'\n']);
        let err = std::str::from_utf8(&bytes).unwrap_err();
        let (msg, line, col) = extract_utf8_error_details(&bytes, &err);
        assert!(msg.contains("invalid UTF-8"));
        assert_eq!(line, Some(2));
        assert_eq!(col, Some(8));
    }

    #[test]
    fn backup_broken_config_bytes_writes_utc_named_backups_and_prunes_to_last_five() {
        let dir = TempDir::new().expect("temp dir");
        let base_time = UNIX_EPOCH + Duration::from_hours(490_896); // 2026-01-01T00:00:00Z

        let mut created = Vec::new();
        for idx in 0..7u64 {
            let ts = base_time + Duration::from_secs(idx);
            let payload = format!("broken_attempt = {idx}\n");
            let path = backup_broken_config_bytes(dir.path(), payload.as_bytes(), ts)
                .expect("create backup");
            created.push(path);
        }

        let remaining = list_broken_config_backups(dir.path()).expect("list backups");
        assert_eq!(remaining.len(), MAX_BROKEN_CONFIG_BACKUPS);
        // Oldest two (idx 0, 1) were pruned; newest five (idx 2..=6) remain in order.
        assert!(!created[0].exists());
        assert!(!created[1].exists());
        for (i, expected_path) in created[2..].iter().enumerate() {
            assert_eq!(&remaining[i], expected_path);
            assert_eq!(
                fs::read_to_string(expected_path).expect("read retained backup"),
                format!("broken_attempt = {}\n", i + 2)
            );
        }
    }

    #[test]
    fn backup_broken_config_bytes_handles_same_second_collisions_and_prunes_oldest() {
        let dir = TempDir::new().expect("temp dir");
        let same_time = UNIX_EPOCH + Duration::from_hours(490_896);

        for idx in 0..6u32 {
            let payload = format!("burst = {idx}\n");
            let path = backup_broken_config_bytes(dir.path(), payload.as_bytes(), same_time)
                .expect("create colliding backup");
            assert!(path.exists());
        }

        let remaining = list_broken_config_backups(dir.path()).expect("list backups");
        assert_eq!(remaining.len(), MAX_BROKEN_CONFIG_BACKUPS);
        assert_eq!(
            fs::read_to_string(&remaining[0]).expect("oldest retained"),
            "burst = 1\n"
        );
        assert_eq!(
            fs::read_to_string(&remaining[4]).expect("newest retained"),
            "burst = 5\n"
        );
    }
}
