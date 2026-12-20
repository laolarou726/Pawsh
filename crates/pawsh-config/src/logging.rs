//! Core application logging settings persisted under `[logging]` in `config.toml`.

use pawsh_core::{DEFAULT_LOG_CHANNEL_CAPACITY, LogLevel, LogRotationConfig};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

fn default_logging_enabled() -> bool {
    true
}

fn default_max_file_size_mb() -> u32 {
    LogConfig::DEFAULT_MAX_FILE_SIZE_MB
}

fn default_max_rotated_files() -> u32 {
    LogConfig::DEFAULT_MAX_ROTATED_FILES
}

fn default_stderr_enabled() -> bool {
    false
}

/// Persisted configuration for Pawsh's non-blocking rotating file logger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogConfig {
    /// Master switch for writing application logs to rotating files on disk.
    #[serde(default = "default_logging_enabled")]
    pub enabled: bool,
    /// Active log verbosity level (`error`, `warn`, `info`, `debug`, `trace`).
    pub level: LogLevel,
    /// Maximum size of a single log file in MiB before rolling (`1..=100`, default `10`).
    #[serde(default = "default_max_file_size_mb")]
    pub max_file_size_mb: u32,
    /// Maximum number of rotated + active log files retained (`1..=30`, default `7`).
    #[serde(default = "default_max_rotated_files")]
    pub max_rotated_files: u32,
    /// Whether to mirror formatted logs to stderr (defaults to `false`; release builds write
    /// exclusively to rotating log files unless `PAWSH_LOG_STDERR=1` is set).
    #[serde(default = "default_stderr_enabled")]
    pub stderr_enabled: bool,
    /// Optional custom log directory; `None` resolves to `<config_root>/logs`.
    pub log_dir: Option<PathBuf>,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            enabled: default_logging_enabled(),
            level: LogLevel::Info,
            max_file_size_mb: Self::DEFAULT_MAX_FILE_SIZE_MB,
            max_rotated_files: Self::DEFAULT_MAX_ROTATED_FILES,
            stderr_enabled: default_stderr_enabled(),
            log_dir: None,
        }
    }
}

impl LogConfig {
    pub const MIN_MAX_FILE_SIZE_MB: u32 = 1;
    pub const MAX_MAX_FILE_SIZE_MB: u32 = 100;
    pub const DEFAULT_MAX_FILE_SIZE_MB: u32 = 10;

    pub const MIN_MAX_ROTATED_FILES: u32 = 1;
    pub const MAX_MAX_ROTATED_FILES: u32 = 30;
    pub const DEFAULT_MAX_ROTATED_FILES: u32 = 7;

    /// Returns a copy with all numeric bounds sanitized.
    pub fn clamped(&self) -> Self {
        let log_dir = self
            .log_dir
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
            .cloned();
        Self {
            enabled: self.enabled,
            level: self.level,
            max_file_size_mb: self
                .max_file_size_mb
                .clamp(Self::MIN_MAX_FILE_SIZE_MB, Self::MAX_MAX_FILE_SIZE_MB),
            max_rotated_files: self
                .max_rotated_files
                .clamp(Self::MIN_MAX_ROTATED_FILES, Self::MAX_MAX_ROTATED_FILES),
            stderr_enabled: self.stderr_enabled,
            log_dir,
        }
    }

    /// Resolves the effective log directory (`log_dir` or `<config_root>/logs`).
    pub fn effective_log_dir(&self, config_root: &Path) -> PathBuf {
        self.log_dir
            .as_ref()
            .filter(|p| !p.as_os_str().is_empty())
            .cloned()
            .unwrap_or_else(|| config_root.join("logs"))
    }

    /// Converts into a [`LogRotationConfig`] for [`pawsh_core::NonBlockingLogSink::new`].
    pub fn to_rotation_config(&self, config_root: &Path) -> LogRotationConfig {
        let c = self.clamped();
        LogRotationConfig {
            dir: c.effective_log_dir(config_root),
            file_prefix: "pawsh".to_string(),
            max_file_bytes: u64::from(c.max_file_size_mb) * 1024 * 1024,
            max_files: c.max_rotated_files as usize,
            channel_capacity: DEFAULT_LOG_CHANNEL_CAPACITY,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_log_config_enables_file_logging_and_disables_stderr() {
        let cfg = LogConfig::default();
        assert!(cfg.enabled);
        assert!(!cfg.stderr_enabled);
    }

    #[test]
    fn log_config_clamps_bounds_and_builds_rotation_config() {
        let cfg = LogConfig {
            enabled: true,
            level: LogLevel::Debug,
            max_file_size_mb: 500,
            max_rotated_files: 0,
            stderr_enabled: false,
            log_dir: None,
        };
        let clamped = cfg.clamped();
        assert_eq!(clamped.max_file_size_mb, LogConfig::MAX_MAX_FILE_SIZE_MB);
        assert_eq!(clamped.max_rotated_files, LogConfig::MIN_MAX_ROTATED_FILES);

        let rot = clamped.to_rotation_config(Path::new("/tmp/pawsh"));
        assert_eq!(rot.dir, PathBuf::from("/tmp/pawsh/logs"));
        assert_eq!(rot.max_file_bytes, 100 * 1024 * 1024);
        assert_eq!(rot.max_files, 1);
    }
}
