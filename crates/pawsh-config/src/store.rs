use crate::model::{AppConfig, Theme};
use crate::registry::ThemeRegistry;
use std::path::{Path, PathBuf};
use thiserror::Error;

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
}

/// Manages disk persistence for `config.toml` and custom theme files under
/// the OS-standard Pawsh configuration directory.
#[derive(Clone, Debug)]
pub struct ConfigStore {
    root_dir: PathBuf,
}

impl ConfigStore {
    /// Creates a store rooted at `<os_config_dir>/pawsh` (with fallback to `~/.config/pawsh`).
    pub fn default_location() -> Self {
        let root_dir = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("pawsh");
        Self { root_dir }
    }

    /// Creates a store rooted at an explicit directory (useful for tests).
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

    /// Loads `config.toml` if present, or returns [`AppConfig::default()`].
    pub fn load_config(&self) -> Result<AppConfig, ConfigError> {
        let path = self.config_path();
        if !path.exists() {
            return Ok(AppConfig::default());
        }
        let raw = std::fs::read_to_string(&path).map_err(|source| ConfigError::Io {
            path: path.clone(),
            source,
        })?;
        let cfg: AppConfig = toml::from_str(&raw)?;
        Ok(cfg)
    }

    /// Persists `config.toml` cleanly, creating parent directories if needed.
    pub fn save_config(&self, config: &AppConfig) -> Result<(), ConfigError> {
        std::fs::create_dir_all(&self.root_dir).map_err(|source| ConfigError::Io {
            path: self.root_dir.clone(),
            source,
        })?;
        let path = self.config_path();
        let serialized = toml::to_string_pretty(config)?;
        std::fs::write(&path, serialized).map_err(|source| ConfigError::Io { path, source })?;
        Ok(())
    }

    /// Loads all built-in themes plus any user custom `.toml` themes from `themes/`.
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
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("toml") {
                if let Ok(raw) = std::fs::read_to_string(&path) {
                    if let Ok(mut theme) = toml::from_str::<Theme>(&raw) {
                        theme.builtin = false;
                        registry.upsert(theme);
                    }
                }
            }
        }
        Ok(registry)
    }

    /// Saves a single custom theme file as `themes/<id>.toml`.
    pub fn save_custom_theme(&self, theme: &Theme) -> Result<PathBuf, ConfigError> {
        let dir = self.themes_dir();
        std::fs::create_dir_all(&dir).map_err(|source| ConfigError::Io {
            path: dir.clone(),
            source,
        })?;
        let path = dir.join(format!("{}.toml", theme.id));
        let serialized = toml::to_string_pretty(theme)?;
        std::fs::write(&path, serialized).map_err(|source| ConfigError::Io {
            path: path.clone(),
            source,
        })?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn config_store_roundtrips_toml() {
        let dir = TempDir::new().unwrap();
        let store = ConfigStore::at_dir(dir.path());
        let mut cfg = AppConfig::default();
        cfg.acrylic.window_opacity = 0.75;
        store.save_config(&cfg).unwrap();

        let loaded = store.load_config().unwrap();
        assert_eq!(loaded, cfg);
    }
}
