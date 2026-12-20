use crate::app_config::{AppConfig, migrate_legacy_v0_table};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use thiserror::Error;

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Errors returned while loading or persisting Pawsh configuration files.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse TOML configuration: {0}")]
    TomlDeserialize(#[from] toml::de::Error),
    #[error("failed to serialize TOML configuration: {0}")]
    TomlSerialize(#[from] toml::ser::Error),
    #[error("failed to parse/serialize JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Manages disk persistence for `config.toml` and plugin-scoped data directories
/// under the OS-standard Pawsh configuration directory using atomic write-and-rename.
#[derive(Clone, Debug)]
pub struct ConfigStore {
    root_dir: PathBuf,
}

impl ConfigStore {
    /// Creates a store rooted at `<os_config_dir>/pawsh` (with fallback to `~/.config/pawsh`).
    pub fn default_location() -> Self {
        let base = dirs::config_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            root_dir: base.join("pawsh"),
        }
    }

    /// Creates a store rooted at an explicit directory (useful for isolated tests).
    pub fn at_dir(root_dir: impl Into<PathBuf>) -> Self {
        Self {
            root_dir: root_dir.into(),
        }
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn config_path(&self) -> PathBuf {
        self.root_dir.join("config.toml")
    }

    /// Returns a plugin-scoped data subdirectory under `<root_dir>/plugins/<sanitized_id>`.
    pub fn plugin_data_dir(&self, plugin_id: &str) -> PathBuf {
        let safe: String = plugin_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.root_dir.join("plugins").join(safe)
    }

    /// Loads `config.toml` if present, automatically migrating any legacy v0 top-level fields
    /// into `[plugins.settings.*]`. If missing, initializes it cleanly with [`AppConfig::default()`].
    pub fn load_config(&self) -> Result<AppConfig, ConfigError> {
        let path = self.config_path();
        if !path.exists() {
            let defaults = AppConfig::default();
            if let Err(err) = self.save_config(&defaults) {
                tracing::warn!(
                    ?err,
                    path = %path.display(),
                    "failed to write initial default config.toml; continuing with in-memory defaults"
                );
            }
            return Ok(defaults);
        }

        let raw = std::fs::read_to_string(&path).map_err(|source| ConfigError::Io {
            path: path.clone(),
            source,
        })?;
        let mut table: toml::Table = toml::from_str(&raw)?;
        let migrated = migrate_legacy_v0_table(&mut table);
        let cfg: AppConfig = toml::Value::Table(table).try_into()?;
        let clamped = cfg.clamped();

        if migrated {
            tracing::info!(
                path = %path.display(),
                "migrated legacy v0 config.toml keys into [plugins.settings.*]"
            );
            if let Err(err) = self.save_config(&clamped) {
                tracing::warn!(?err, "failed to persist migrated config.toml");
            }
        }

        Ok(clamped)
    }

    /// Loads `config.toml` and falls back to [`AppConfig::default()`] on any I/O or parse error.
    pub fn load_config_or_default(&self) -> AppConfig {
        match self.load_config() {
            Ok(cfg) => cfg,
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %self.config_path().display(),
                    "falling back to default Pawsh configuration"
                );
                AppConfig::default()
            }
        }
    }

    /// Atomically persists `config.toml` using write-temp-and-rename.
    pub fn save_config(&self, config: &AppConfig) -> Result<(), ConfigError> {
        let path = self.config_path();
        let sanitized = config.clamped();
        let serialized = toml::to_string_pretty(&sanitized)?;
        atomic_write(&path, serialized.as_bytes())
    }

    /// Exposes atomic file writes for plugin stores (e.g. `themes/*.toml`).
    pub fn atomic_write_file(target: &Path, bytes: &[u8]) -> Result<(), ConfigError> {
        atomic_write(target, bytes)
    }
}

/// Atomically writes `bytes` to `target` by creating a unique sibling temp file,
/// flushing with `sync_all`, and renaming it into place.
pub fn atomic_write(target: &Path, bytes: &[u8]) -> Result<(), ConfigError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
        path: parent.to_path_buf(),
        source,
    })?;

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config");
    let pid = std::process::id();
    let seq = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{pid}.{seq}"));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(source) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(ConfigError::Io {
            path: tmp_path,
            source,
        });
    }

    if let Err(err) = rename_replacing(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(ConfigError::Io {
            path: target.to_path_buf(),
            source: err,
        });
    }

    Ok(())
}

fn rename_replacing(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) if to.exists() => {
            std::fs::remove_file(to)?;
            std::fs::rename(from, to)
        }
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::CursorStyle;
    use tempfile::TempDir;

    #[test]
    fn missing_config_gracefully_creates_default_file() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        assert!(!store.config_path().exists());

        let loaded = store.load_config().unwrap();
        assert_eq!(loaded, AppConfig::default());
        assert!(store.config_path().exists());

        let reloaded = store.load_config().unwrap();
        assert_eq!(reloaded, AppConfig::default());
    }

    #[test]
    fn config_store_atomic_save_and_reload_leaves_no_temp_files() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());

        let mut cfg = AppConfig::default();
        cfg.terminal.cursor_style = CursorStyle::Beam;
        cfg.terminal.bold_as_bright = false;
        cfg.plugins.set_enabled("pawsh.ssh", false);
        cfg.plugins
            .set_raw(
                "pawsh.themes",
                toml::Value::Table(toml::Table::from_iter([(
                    "active_theme".to_string(),
                    toml::Value::String("rose-pine".to_string()),
                )])),
            );

        store.save_config(&cfg).unwrap();
        let loaded = store.load_config().unwrap();
        assert_eq!(loaded, cfg);

        let entries: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        assert_eq!(entries, vec!["config.toml".to_string()]);
    }

    #[test]
    fn load_config_clamps_out_of_range_and_migrates_legacy_v0() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        std::fs::write(
            store.config_path(),
            r#"
active_theme = "nord"
sidebar_open = false

[acrylic]
backdrop_mode = "acrylic"
window_opacity = 0.80
show_status_bar = true

[terminal]
font_size = 2.0
scrollback_lines = 10
"#,
        )
        .unwrap();

        let loaded = store.load_config().unwrap();
        assert_eq!(loaded.terminal.font_size, 9.0);
        assert_eq!(loaded.terminal.scrollback_lines, 500);
        assert_eq!(
            loaded
                .plugins
                .raw_settings("pawsh.themes")
                .and_then(|v| v.get("active_theme"))
                .and_then(|v| v.as_str()),
            Some("nord")
        );
        assert_eq!(
            loaded
                .plugins
                .raw_settings("pawsh.ssh")
                .and_then(|v| v.get("sidebar_open"))
                .and_then(toml::Value::as_bool),
            Some(false)
        );
    }

    #[test]
    fn config_store_preserves_font_fallback_chain() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());

        std::fs::write(
            store.config_path(),
            r#"
[terminal]
font_family = "SF Mono"
font_size = 13.5
"#,
        )
        .unwrap();

        let mut loaded = store.load_config().unwrap();
        assert_eq!(loaded.terminal.font_family, "SF Mono");
        assert_ne!(loaded.terminal.font_fallbacks, [] as [String; 0]);

        loaded.terminal.set_font_chain(vec![
            "Symbols Nerd Font Mono".to_string(),
            "JetBrains Mono".to_string(),
            "PingFang SC".to_string(),
        ]);
        store.save_config(&loaded).unwrap();

        let reloaded = store.load_config().unwrap();
        assert_eq!(
            reloaded.terminal.font_chain(),
            vec![
                "Symbols Nerd Font Mono".to_string(),
                "JetBrains Mono".to_string(),
                "PingFang SC".to_string(),
            ]
        );
    }
}
