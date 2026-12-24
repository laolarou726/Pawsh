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

fn normalize_log_dir_path(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        return None;
    }
    match path.to_str() {
        Some(raw) => LogConfig::normalize_log_dir(raw),
        None => Some(path.to_path_buf()),
    }
}

fn deserialize_optional_log_dir<'de, D>(deserializer: D) -> Result<Option<PathBuf>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<PathBuf>::deserialize(deserializer)?;
    Ok(raw.as_deref().and_then(normalize_log_dir_path))
}

fn expand_tilde_with_home(path: &Path, home_dir: Option<&Path>) -> PathBuf {
    let Some(home) = home_dir else {
        return path.to_path_buf();
    };
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    if raw == "~" {
        return home.to_path_buf();
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        return if rest.is_empty() {
            home.to_path_buf()
        } else {
            home.join(rest)
        };
    }
    path.to_path_buf()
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
    #[serde(
        default,
        deserialize_with = "deserialize_optional_log_dir",
        skip_serializing_if = "Option::is_none"
    )]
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

    /// Returns the platform default log directory (`<config_root>/logs`).
    pub fn default_log_dir(config_root: &Path) -> PathBuf {
        config_root.join("logs")
    }

    /// Normalizes a raw user-entered log directory string by trimming whitespace and mapping
    /// empty/whitespace-only inputs to `None` (platform default).
    pub fn normalize_log_dir(raw: &str) -> Option<PathBuf> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(PathBuf::from(trimmed))
        }
    }

    /// Returns the sanitized custom log directory override, or `None` when unset or blank.
    pub fn normalized_log_dir(&self) -> Option<PathBuf> {
        self.log_dir.as_deref().and_then(normalize_log_dir_path)
    }

    /// Returns `true` when a non-empty custom log directory override is configured.
    pub fn is_custom_log_dir(&self) -> bool {
        self.normalized_log_dir().is_some()
    }

    /// Returns a copy with all numeric bounds and optional log directory path sanitized.
    pub fn clamped(&self) -> Self {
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
            log_dir: self.normalized_log_dir(),
        }
    }

    /// Resolves the effective log directory (`log_dir` or `<config_root>/logs`), expanding
    /// leading `~` against the user's home directory and anchoring relative paths under
    /// `config_root`.
    pub fn effective_log_dir(&self, config_root: &Path) -> PathBuf {
        let home = dirs::home_dir();
        self.effective_log_dir_with_home(config_root, home.as_deref())
    }

    /// Resolves the effective log directory using an explicit `home_dir` for `~` expansion.
    pub fn effective_log_dir_with_home(
        &self,
        config_root: &Path,
        home_dir: Option<&Path>,
    ) -> PathBuf {
        let Some(custom) = self.normalized_log_dir() else {
            return Self::default_log_dir(config_root);
        };
        let expanded = expand_tilde_with_home(&custom, home_dir);
        if expanded.is_absolute() {
            expanded
        } else {
            config_root.join(expanded)
        }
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
        assert_eq!(cfg.log_dir, None);
        assert!(!cfg.is_custom_log_dir());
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

    #[test]
    fn log_dir_deserialization_handles_omitted_null_empty_and_whitespace() {
        let root = Path::new("/tmp/pawsh-cfg");

        // Backward compatibility: legacy config without `log_dir` falls back to default.
        let omitted: LogConfig = toml::from_str("enabled = true\nlevel = \"warn\"\n").unwrap();
        assert_eq!(omitted.log_dir, None);
        assert_eq!(omitted.effective_log_dir(root), root.join("logs"));

        // Empty or whitespace-only TOML strings normalize to `None`.
        let empty_toml: LogConfig = toml::from_str("log_dir = \"\"\n").unwrap();
        assert_eq!(empty_toml.log_dir, None);
        assert_eq!(empty_toml.effective_log_dir(root), root.join("logs"));

        let ws_toml: LogConfig = toml::from_str("log_dir = \"   \\t  \"\n").unwrap();
        assert_eq!(ws_toml.log_dir, None);
        assert_eq!(ws_toml.effective_log_dir(root), root.join("logs"));

        // JSON null / empty / whitespace also normalize cleanly to `None`.
        let null_json: LogConfig = serde_json::from_str(r#"{"log_dir": null}"#).unwrap();
        assert_eq!(null_json.log_dir, None);
        let ws_json: LogConfig = serde_json::from_str(r#"{"log_dir": "  "}"#).unwrap();
        assert_eq!(ws_json.log_dir, None);

        // Leading/trailing whitespace around a valid custom path is trimmed.
        let custom_toml: LogConfig = toml::from_str("log_dir = \"  /var/log/pawsh  \"\n").unwrap();
        assert_eq!(custom_toml.log_dir, Some(PathBuf::from("/var/log/pawsh")));
        assert!(custom_toml.is_custom_log_dir());
    }

    #[test]
    fn log_dir_serialization_omits_none_and_roundtrips_custom_path() {
        let default_toml = toml::to_string(&LogConfig::default()).unwrap();
        assert!(
            !default_toml.contains("log_dir"),
            "default serialization should omit unset log_dir: {default_toml}"
        );

        let custom = LogConfig {
            log_dir: Some(PathBuf::from("/var/log/pawsh-custom")),
            ..LogConfig::default()
        };
        let encoded = toml::to_string(&custom).unwrap();
        assert!(encoded.contains("log_dir"));
        let decoded: LogConfig = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded, custom);
    }

    #[test]
    fn log_dir_normalization_and_path_resolution_rules() {
        let root = if cfg!(windows) {
            Path::new(r"C:\Users\tester\AppData\Roaming\pawsh")
        } else {
            Path::new("/home/tester/.config/pawsh")
        };
        let home = if cfg!(windows) {
            Path::new(r"C:\Users\tester")
        } else {
            Path::new("/home/tester")
        };

        assert_eq!(LogConfig::normalize_log_dir(""), None);
        assert_eq!(LogConfig::normalize_log_dir("   \n\t "), None);
        assert_eq!(
            LogConfig::normalize_log_dir("  custom/logs  "),
            Some(PathBuf::from("custom/logs"))
        );

        // Programmatic whitespace-only path normalizes in both `clamped()` and `effective_log_dir()`.
        let blank_cfg = LogConfig {
            log_dir: Some(PathBuf::from("   ")),
            ..LogConfig::default()
        };
        assert_eq!(blank_cfg.clamped().log_dir, None);
        assert_eq!(
            blank_cfg.effective_log_dir_with_home(root, Some(home)),
            root.join("logs")
        );

        // Relative custom path resolves under `config_root`.
        let rel_cfg = LogConfig {
            log_dir: Some(PathBuf::from("my-logs/nested")),
            ..LogConfig::default()
        };
        assert_eq!(
            rel_cfg.effective_log_dir_with_home(root, Some(home)),
            root.join("my-logs/nested")
        );

        // Tilde expansion resolves against `home_dir`.
        let tilde_cfg = LogConfig {
            log_dir: Some(PathBuf::from("~/pawsh-logs")),
            ..LogConfig::default()
        };
        assert_eq!(
            tilde_cfg.effective_log_dir_with_home(root, Some(home)),
            home.join("pawsh-logs")
        );

        let tilde_only = LogConfig {
            log_dir: Some(PathBuf::from("~")),
            ..LogConfig::default()
        };
        assert_eq!(
            tilde_only.effective_log_dir_with_home(root, Some(home)),
            home.to_path_buf()
        );

        // Absolute custom path is preserved verbatim.
        let abs_dir = if cfg!(windows) {
            PathBuf::from(r"D:\PawshLogs")
        } else {
            PathBuf::from("/var/log/pawsh")
        };
        let abs_cfg = LogConfig {
            log_dir: Some(abs_dir.clone()),
            ..LogConfig::default()
        };
        assert_eq!(
            abs_cfg.effective_log_dir_with_home(root, Some(home)),
            abs_dir
        );
        assert_eq!(abs_cfg.to_rotation_config(root).dir, abs_dir);
    }
}
