use crate::model::{AppConfig, Theme, is_valid_theme_id};
use crate::registry::{ThemeError, ThemeRegistry};
use std::collections::HashSet;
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
    #[error("failed to parse/serialize JSON theme: {0}")]
    Json(#[from] serde_json::Error),
    #[error("theme error: {0}")]
    Theme(#[from] ThemeError),
    #[error("invalid theme identifier '{0}'")]
    InvalidThemeId(String),
}

/// Manages disk persistence for `config.toml` and custom theme files (`themes/*.toml`)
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

    /// Creates a store rooted at an explicit directory (useful for isolated unit tests).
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

    pub fn themes_dir(&self) -> PathBuf {
        self.root_dir.join("themes")
    }

    /// Resolves `themes/<theme_id>.toml` after validating `theme_id` against path traversal.
    pub fn theme_path(&self, theme_id: &str) -> Result<PathBuf, ConfigError> {
        if !is_valid_theme_id(theme_id) {
            return Err(ConfigError::InvalidThemeId(theme_id.to_string()));
        }
        Ok(self.themes_dir().join(format!("{theme_id}.toml")))
    }

    /// Loads `config.toml` if present; if missing, gracefully initializes it with
    /// [`AppConfig::default()`] and returns defaults.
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
        let cfg: AppConfig = toml::from_str(&raw)?;
        Ok(cfg.clamped())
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

    /// Atomically persists `config.toml` using write-temp-and-rename, creating parent
    /// directories if needed.
    pub fn save_config(&self, config: &AppConfig) -> Result<(), ConfigError> {
        let path = self.config_path();
        let sanitized = config.clamped();
        let serialized = toml::to_string_pretty(&sanitized)?;
        atomic_write(&path, serialized.as_bytes())
    }

    /// Loads all 8 built-in themes and merges any valid custom `.toml` themes from `themes/`.
    pub fn load_theme_registry(&self) -> Result<ThemeRegistry, ConfigError> {
        let mut registry = ThemeRegistry::with_builtins();
        let dir = self.themes_dir();
        if !dir.exists() {
            return Ok(registry);
        }
        let entries = std::fs::read_dir(&dir).map_err(|source| ConfigError::Io {
            path: dir.clone(),
            source,
        })?;

        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                let is_hidden = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'));
                !is_hidden && path.extension().and_then(|e| e.to_str()) == Some("toml")
            })
            .collect();
        paths.sort();

        for path in paths {
            match std::fs::read_to_string(&path) {
                Ok(raw) => match ThemeRegistry::parse_theme_str(&raw) {
                    Ok(theme) => {
                        registry.upsert_custom(theme);
                    }
                    Err(err) => {
                        tracing::warn!(
                            ?err,
                            path = %path.display(),
                            "skipping invalid custom theme file"
                        );
                    }
                },
                Err(err) => {
                    tracing::warn!(
                        ?err,
                        path = %path.display(),
                        "could not read custom theme file"
                    );
                }
            }
        }
        Ok(registry)
    }

    /// Atomically saves a single custom theme (or customized built-in override) as
    /// `themes/<id>.toml`.
    pub fn save_custom_theme(&self, theme: &Theme) -> Result<PathBuf, ConfigError> {
        let path = self.theme_path(&theme.id)?;
        let sanitized = theme.clamped();
        sanitized
            .validate()
            .map_err(|msg| ConfigError::Theme(ThemeError::Validation(msg)))?;
        let serialized = toml::to_string_pretty(&sanitized)?;
        atomic_write(&path, serialized.as_bytes())?;
        Ok(path)
    }

    /// Removes `themes/<theme_id>.toml` from disk if present. Returns `true` if a file was deleted.
    pub fn delete_custom_theme(&self, theme_id: &str) -> Result<bool, ConfigError> {
        let path = self.theme_path(theme_id)?;
        if !path.exists() {
            return Ok(false);
        }
        std::fs::remove_file(&path).map_err(|source| ConfigError::Io { path, source })?;
        Ok(true)
    }

    /// Synchronizes all custom themes and modified built-in overrides from `registry`
    /// to `themes/*.toml`, removing stale theme files for deleted or reset themes.
    pub fn save_theme_registry(
        &self,
        registry: &ThemeRegistry,
    ) -> Result<Vec<PathBuf>, ConfigError> {
        let custom = registry.custom_themes();
        let mut active_ids = HashSet::with_capacity(custom.len());
        let mut saved_paths = Vec::with_capacity(custom.len());

        for theme in custom {
            active_ids.insert(theme.id.clone());
            saved_paths.push(self.save_custom_theme(theme)?);
        }

        let dir = self.themes_dir();
        if dir.exists() {
            let entries = std::fs::read_dir(&dir).map_err(|source| ConfigError::Io {
                path: dir.clone(),
                source,
            })?;
            for entry in entries.flatten() {
                let path = entry.path();
                let is_toml = path.extension().and_then(|e| e.to_str()) == Some("toml");
                let is_hidden = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'));
                if is_toml
                    && !is_hidden
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && !active_ids.contains(stem)
                {
                    std::fs::remove_file(&path).map_err(|source| ConfigError::Io {
                        path: path.clone(),
                        source,
                    })?;
                }
            }
        }

        saved_paths.sort();
        Ok(saved_paths)
    }

    /// Loads both `config.toml` and the merged [`ThemeRegistry`] (built-ins + custom themes).
    pub fn load_all(&self) -> Result<(AppConfig, ThemeRegistry), ConfigError> {
        let config = self.load_config()?;
        let themes = self.load_theme_registry()?;
        Ok((config, themes))
    }
}

/// Atomically writes `bytes` to `target` by creating a unique sibling temp file,
/// flushing with `sync_all`, and renaming it into place.
fn atomic_write(target: &Path, bytes: &[u8]) -> Result<(), ConfigError> {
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
    use crate::model::{BackdropMode, CursorStyle, SshHostConfig, ThemeColorSlot};
    use pawsh_core::RgbColor;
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

        let mut cfg = AppConfig {
            active_theme: "rose-pine".to_string(),
            ..AppConfig::default()
        };
        cfg.acrylic.backdrop_mode = BackdropMode::Acrylic;
        cfg.acrylic.window_opacity = 0.75;
        cfg.terminal.cursor_style = CursorStyle::Beam;
        cfg.terminal.bold_as_bright = false;
        cfg.upsert_ssh_host(SshHostConfig::new("edge-gw", "198.51.100.7", "root"));

        store.save_config(&cfg).unwrap();

        // Overwrite atomically with updated values.
        cfg.acrylic.window_opacity = 0.86;
        cfg.sidebar_width = 290.0;
        store.save_config(&cfg).unwrap();

        let loaded = store.load_config().unwrap();
        assert_eq!(loaded, cfg);

        // Verify no leftover temp files exist in root_dir.
        let entries: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        assert_eq!(entries, vec!["config.toml".to_string()]);
    }

    #[test]
    fn load_config_clamps_out_of_range_manual_edits() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        std::fs::write(
            store.config_path(),
            r#"
active_theme = "nord"
sidebar_width = 999.0

[acrylic]
window_opacity = 0.05
chrome_opacity = 2.0
terminal_padding = 128.0

[terminal]
font_size = 2.0
scrollback_lines = 10
"#,
        )
        .unwrap();

        let loaded = store.load_config().unwrap();
        assert_eq!(loaded.active_theme, "nord");
        assert_eq!(loaded.sidebar_width, AppConfig::MAX_SIDEBAR_WIDTH);
        assert_eq!(loaded.acrylic.window_opacity, 0.45);
        assert_eq!(loaded.acrylic.chrome_opacity, 1.0);
        assert_eq!(loaded.acrylic.terminal_padding, 32.0);
        assert_eq!(loaded.terminal.font_size, 9.0);
        assert_eq!(loaded.terminal.scrollback_lines, 500);
    }

    #[test]
    fn custom_themes_and_modified_builtins_persist_and_sync() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());

        let mut registry = ThemeRegistry::with_builtins();
        let custom = registry
            .duplicate_theme("gruvbox-dark", "Gruvbox Sunset")
            .unwrap()
            .with_color_override(ThemeColorSlot::Accent, RgbColor::from_u32(0xFF5E5B));
        registry.upsert_custom(custom.clone());

        let modded_dracula = registry
            .get("dracula")
            .unwrap()
            .with_color_override(ThemeColorSlot::Cursor, RgbColor::from_u32(0x50FA7B));
        registry.upsert_custom(modded_dracula);

        let saved_paths = store.save_theme_registry(&registry).unwrap();
        assert_eq!(saved_paths.len(), 2);
        assert!(store.themes_dir().join("gruvbox-sunset.toml").exists());
        assert!(store.themes_dir().join("dracula.toml").exists());

        // Reload from disk into a fresh registry and confirm merged state.
        let reloaded = store.load_theme_registry().unwrap();
        assert_eq!(reloaded.list().len(), 9);
        assert_eq!(
            reloaded.get("gruvbox-sunset").unwrap().colors.accent,
            RgbColor::from_u32(0xFF5E5B)
        );
        assert_eq!(
            reloaded.get("dracula").unwrap().colors.cursor,
            RgbColor::from_u32(0x50FA7B)
        );
        assert!(reloaded.is_modified_builtin("dracula"));

        // Reset dracula and delete custom theme; syncing removes stale files on disk.
        registry.reset_to_builtin("dracula").unwrap();
        assert!(registry.delete_custom("gruvbox-sunset"));
        let saved_after_reset = store.save_theme_registry(&registry).unwrap();
        assert!(saved_after_reset.is_empty());
        assert!(!store.themes_dir().join("gruvbox-sunset.toml").exists());
        assert!(!store.themes_dir().join("dracula.toml").exists());

        let reloaded_clean = store.load_theme_registry().unwrap();
        assert_eq!(reloaded_clean.list().len(), 8);
        assert!(!reloaded_clean.is_modified_builtin("dracula"));
        assert_eq!(
            reloaded_clean.get("dracula").unwrap().colors.cursor,
            RgbColor::from_u32(0xF8F8F2)
        );
    }

    #[test]
    fn corrupt_theme_file_is_skipped_gracefully_and_path_traversal_rejected() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        std::fs::create_dir_all(store.themes_dir()).unwrap();
        std::fs::write(store.themes_dir().join("broken.toml"), "not valid = [[[").unwrap();

        let mut reg = ThemeRegistry::with_builtins();
        let valid = reg.duplicate_theme("nord", "Nord Ice").unwrap();
        store.save_custom_theme(&valid).unwrap();

        let loaded = store.load_theme_registry().unwrap();
        assert_eq!(loaded.list().len(), 9);
        assert!(loaded.get("nord-ice").is_some());

        // Reject unsafe theme IDs.
        let mut bad_theme = valid;
        bad_theme.id = "../escape".to_string();
        assert!(matches!(
            store.save_custom_theme(&bad_theme),
            Err(ConfigError::InvalidThemeId(_))
        ));
        assert!(matches!(
            store.delete_custom_theme("../escape"),
            Err(ConfigError::InvalidThemeId(_))
        ));
    }

    #[test]
    fn config_store_loads_legacy_config_and_persists_font_fallback_chain() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());

        // Legacy config.toml omitting `font_fallbacks`.
        std::fs::write(
            store.config_path(),
            r#"
active_theme = "pawsh-obsidian"

[terminal]
font_family = "SF Mono"
font_size = 13.5
"#,
        )
        .unwrap();

        let mut loaded = store.load_config().unwrap();
        assert_eq!(loaded.terminal.font_family, "SF Mono");
        assert!(!loaded.terminal.font_fallbacks.is_empty());

        // Reorder into an Icon -> English -> CJK chain and round-trip through disk.
        loaded.terminal.set_font_chain(vec![
            "Symbols Nerd Font Mono".to_string(),
            "JetBrains Mono".to_string(),
            "PingFang SC".to_string(),
        ]);
        store.save_config(&loaded).unwrap();

        let reloaded = store.load_config().unwrap();
        assert_eq!(reloaded.terminal.font_family, "Symbols Nerd Font Mono");
        assert_eq!(
            reloaded.terminal.font_fallbacks,
            vec!["JetBrains Mono".to_string(), "PingFang SC".to_string()]
        );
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
