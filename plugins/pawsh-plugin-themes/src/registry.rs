//! Theme registry, native TOML/JSON + 5 community format importers, and atomic `themes/*.toml`
//! disk persistence.
//!
//! Disk themes are loaded lazily ONLY when `pawsh.themes` activates and cleared on deactivate.

use crate::builtins::{
    BUILTIN_THEME_IDS, all_builtins, builtin_theme, is_builtin_id, pawsh_obsidian,
};
pub use crate::importers::{
    ContrastWarningKind, ThemeImportFormat, ThemeImportReport, WCAG_AA_MIN_RATIO,
    detect_theme_format, ensure_wcag_contrast, parse_community_color, parse_theme_with_report,
};
use pawsh_config::ConfigError;
use pawsh_core::{ThemePalette, is_valid_theme_id, slugify_theme_id};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;
use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ThemeFileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

impl ThemeFileStamp {
    fn from_metadata(meta: &std::fs::Metadata) -> Self {
        Self {
            modified: meta.modified().ok(),
            len: meta.len(),
        }
    }

    #[inline]
    fn is_cacheable(self) -> bool {
        self.modified.is_some()
    }
}

#[derive(Clone, Debug)]
struct CachedThemeFile {
    stamp: ThemeFileStamp,
    /// `Some(palette)` for a valid custom theme, `None` for an unchanged invalid file.
    palette: Option<ThemePalette>,
}

#[derive(Clone, Debug, Default)]
struct DirThemeCache {
    files: BTreeMap<OsString, CachedThemeFile>,
    registry: ThemeRegistry,
    #[cfg(test)]
    total_file_reads: u64,
}

static THEME_DIR_CACHE: OnceLock<Mutex<HashMap<PathBuf, DirThemeCache>>> = OnceLock::new();

fn theme_dir_cache() -> &'static Mutex<HashMap<PathBuf, DirThemeCache>> {
    THEME_DIR_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn dir_cache_key(themes_dir: &Path) -> PathBuf {
    std::fs::canonicalize(themes_dir).unwrap_or_else(|_| themes_dir.to_path_buf())
}

fn invalidate_dir_cache(themes_dir: &Path) {
    let key = dir_cache_key(themes_dir);
    if let Ok(mut map) = theme_dir_cache().lock() {
        map.remove(&key);
        if key != themes_dir {
            map.remove(themes_dir);
        }
    }
}

/// Errors returned during theme lookup, validation, serialization, import, or disk I/O.
#[derive(Debug, Error)]
pub enum ThemeError {
    #[error("theme '{0}' not found")]
    NotFound(String),
    #[error("invalid theme definition: {0}")]
    Validation(String),
    #[error("invalid theme identifier '{0}'")]
    InvalidThemeId(String),
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("config storage error: {0}")]
    Config(#[from] ConfigError),
    #[error("failed to serialize theme as TOML: {0}")]
    TomlSerialize(#[from] toml::ser::Error),
    #[error("failed to parse TOML theme: {0}")]
    TomlDeserialize(#[from] toml::de::Error),
    #[error("failed to parse/serialize JSON theme: {0}")]
    Json(#[from] serde_json::Error),
}

/// Registry managing all 8 curated built-in themes plus user-customized themes.
#[derive(Clone, Debug, Default)]
pub struct ThemeRegistry {
    themes: BTreeMap<String, ThemePalette>,
}

impl ThemeRegistry {
    /// Constructs an empty registry (used while `pawsh.themes` is inactive).
    pub fn empty() -> Self {
        Self {
            themes: BTreeMap::new(),
        }
    }

    /// Constructs a registry populated with all 8 curated built-in Pawsh themes.
    pub fn with_builtins() -> Self {
        let mut themes = BTreeMap::new();
        for theme in all_builtins() {
            themes.insert(theme.id.clone(), theme);
        }
        Self { themes }
    }

    /// Clears all loaded themes from memory (invoked on plugin deactivation).
    pub fn clear(&mut self) {
        self.themes.clear();
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.themes.is_empty()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.themes.len()
    }

    /// Returns the pristine built-in definition for `id`, if `id` is a built-in theme.
    pub fn builtin_theme(id: &str) -> Option<ThemePalette> {
        builtin_theme(id)
    }

    /// Returns `true` if `id` corresponds to one of the 8 built-in themes.
    pub fn is_builtin_id(id: &str) -> bool {
        is_builtin_id(id)
    }

    /// Looks up a theme by identifier.
    pub fn get(&self, id: &str) -> Option<&ThemePalette> {
        self.themes.get(id)
    }

    /// Mutably looks up a theme by identifier.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut ThemePalette> {
        self.themes.get_mut(id)
    }

    /// Resolves a theme by ID (or case-insensitive name/slug match).
    pub fn find_flexible(&self, query: &str) -> Option<&ThemePalette> {
        let trimmed = query.trim();
        if let Some(exact) = self.themes.get(trimmed) {
            return Some(exact);
        }
        let slug = slugify_theme_id(trimmed);
        if let Some(by_slug) = self.themes.get(&slug) {
            return Some(by_slug);
        }
        let lower = trimmed.to_ascii_lowercase();
        self.themes
            .values()
            .find(|t| t.id.eq_ignore_ascii_case(&lower) || t.name.eq_ignore_ascii_case(&lower))
    }

    /// Looks up a theme by identifier, falling back to `Pawsh Obsidian`.
    pub fn get_or_default(&self, id: &str) -> ThemePalette {
        self.themes
            .get(id)
            .cloned()
            .or_else(|| self.themes.get("pawsh-obsidian").cloned())
            .unwrap_or_else(pawsh_obsidian)
    }

    /// Lists all registered themes with the 8 built-in presets first in canonical
    /// `docs/design-spec.md` §4 order, followed by user custom themes sorted by ID.
    pub fn list(&self) -> Vec<&ThemePalette> {
        let mut ordered = Vec::with_capacity(self.themes.len());
        for id in BUILTIN_THEME_IDS {
            if let Some(theme) = self.themes.get(id) {
                ordered.push(theme);
            }
        }
        for (id, theme) in &self.themes {
            if !Self::is_builtin_id(id) {
                ordered.push(theme);
            }
        }
        ordered
    }

    /// Returns `true` if `id` is a built-in theme whose colors or metadata have been customized.
    pub fn is_modified_builtin(&self, id: &str) -> bool {
        let Some(pristine) = Self::builtin_theme(id) else {
            return false;
        };
        match self.themes.get(id) {
            Some(current) => !current.visual_eq(&pristine),
            None => false,
        }
    }

    /// Returns all custom themes plus any modified built-in overrides that should be persisted.
    pub fn custom_themes(&self) -> Vec<&ThemePalette> {
        self.themes
            .iter()
            .filter(|(id, _)| !Self::is_builtin_id(id) || self.is_modified_builtin(id))
            .map(|(_, theme)| theme)
            .collect()
    }

    /// Inserts or replaces a theme in the registry.
    pub fn upsert(&mut self, theme: ThemePalette) {
        self.themes.insert(theme.id.clone(), theme);
    }

    /// Inserts or updates a user-customized theme (or an in-place customization of a
    /// built-in theme). Ensures `id` is non-empty, opacities are clamped, and `builtin`
    /// is marked `false`.
    pub fn upsert_custom(&mut self, mut theme: ThemePalette) -> ThemePalette {
        if theme.id.trim().is_empty() {
            theme.id = slugify_theme_id(&theme.name);
        }
        theme = theme.clamped();
        theme.builtin = false;
        self.themes.insert(theme.id.clone(), theme.clone());
        theme
    }

    /// Creates a mutable custom copy of an existing theme with an explicit `new_id` and `new_name`.
    pub fn duplicate(
        &mut self,
        source_id: &str,
        new_id: String,
        new_name: String,
    ) -> Option<ThemePalette> {
        let mut copy = self.themes.get(source_id)?.clone();
        copy.id = if new_id.trim().is_empty() {
            self.unique_slug_for(&new_name)
        } else {
            new_id
        };
        copy.name = new_name;
        copy.builtin = false;
        self.themes.insert(copy.id.clone(), copy.clone());
        Some(copy)
    }

    /// Duplicates `source_id` under `new_name`, automatically generating a unique
    /// filesystem-safe slug ID.
    pub fn duplicate_theme(
        &mut self,
        source_id: &str,
        new_name: impl Into<String>,
    ) -> Option<ThemePalette> {
        let source = self.themes.get(source_id)?.clone();
        let requested_name = new_name.into();
        let final_name = if requested_name.trim().is_empty() {
            format!("{} (Custom)", source.name)
        } else {
            requested_name.trim().to_string()
        };
        let new_id = self.unique_slug_for(&final_name);
        let mut copy = source;
        copy.id = new_id;
        copy.name = final_name;
        copy.builtin = false;
        self.themes.insert(copy.id.clone(), copy.clone());
        Some(copy)
    }

    /// Restores a built-in theme to its pristine specification from `docs/design-spec.md` §4.
    /// Returns `None` if `id` is not a built-in theme.
    pub fn reset_to_builtin(&mut self, id: &str) -> Option<ThemePalette> {
        let pristine = Self::builtin_theme(id)?;
        self.themes.insert(pristine.id.clone(), pristine.clone());
        Some(pristine)
    }

    /// Deletes a user-created custom theme. Built-in themes cannot be deleted
    /// (use [`Self::reset_to_builtin`] to revert a customized built-in theme).
    pub fn delete_custom(&mut self, id: &str) -> bool {
        if Self::is_builtin_id(id) {
            return false;
        }
        match self.themes.get(id) {
            Some(t) if !t.builtin => self.themes.remove(id).is_some(),
            _ => false,
        }
    }

    /// Backward-compatible alias for [`Self::delete_custom`].
    pub fn remove_custom(&mut self, id: &str) -> bool {
        self.delete_custom(id)
    }

    /// Exports the theme identified by `id` as pretty-printed TOML.
    pub fn export_theme_toml(&self, id: &str) -> Result<String, ThemeError> {
        let theme = self
            .themes
            .get(id)
            .ok_or_else(|| ThemeError::NotFound(id.to_string()))?;
        Ok(toml::to_string_pretty(theme)?)
    }

    /// Exports the theme identified by `id` as pretty-printed JSON.
    pub fn export_theme_json(&self, id: &str) -> Result<String, ThemeError> {
        let theme = self
            .themes
            .get(id)
            .ok_or_else(|| ThemeError::NotFound(id.to_string()))?;
        Ok(serde_json::to_string_pretty(theme)?)
    }

    /// Parses and validates a theme definition from Pawsh TOML/JSON or any of the 5 supported
    /// community formats (iTerm2 `.itermcolors`, Alacritty TOML, Kitty `.conf`, Base16 YAML,
    /// Windows Terminal JSON) without modifying registry state.
    pub fn parse_theme_str(input: &str) -> Result<ThemePalette, ThemeError> {
        Ok(parse_theme_with_report(input, ThemeImportFormat::Auto, None)?.palette)
    }

    /// Parses and validates a theme string with explicit or auto-detected format, returning the
    /// full [`ThemeImportReport`] (detected format, WCAG adjustments, and contrast warnings).
    pub fn parse_theme_str_with_format(
        input: &str,
        format: ThemeImportFormat,
        fallback_name: Option<&str>,
    ) -> Result<ThemeImportReport, ThemeError> {
        parse_theme_with_report(input, format, fallback_name)
    }

    /// Auto-detects Pawsh TOML/JSON or any supported community theme format, validates and
    /// WCAG-verifies all color slots, and registers the imported theme into this registry.
    pub fn import_theme_str(&mut self, input: &str) -> Result<ThemePalette, ThemeError> {
        Ok(self
            .import_theme_str_with_format(input, ThemeImportFormat::Auto, None)?
            .palette)
    }

    /// Imports a theme string under `format` (or auto-detects when [`ThemeImportFormat::Auto`]),
    /// upserting it as a custom theme and returning its full [`ThemeImportReport`].
    pub fn import_theme_str_with_format(
        &mut self,
        input: &str,
        format: ThemeImportFormat,
        fallback_name: Option<&str>,
    ) -> Result<ThemeImportReport, ThemeError> {
        let mut report = parse_theme_with_report(input, format, fallback_name)?;
        if Self::is_builtin_id(&report.palette.id) {
            report.palette.id = self.unique_slug_for(&report.palette.name);
        }
        report.palette = self.upsert_custom(report.palette);
        Ok(report)
    }

    /// Reads and imports a theme file from disk (auto-detecting by content + filename fallback).
    pub fn import_theme_file(
        &mut self,
        path: &Path,
        format: ThemeImportFormat,
    ) -> Result<ThemeImportReport, ThemeError> {
        let raw = std::fs::read_to_string(path).map_err(|source| ThemeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let fallback_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.replace(['_', '-'], " "));
        let effective_format = match format {
            ThemeImportFormat::Auto => {
                // Content auto-detection wins; fall back to extension hint only if needed.
                if let Some(detected) = detect_theme_format(&raw) {
                    if detected == ThemeImportFormat::PawshToml
                        && let Some(ext_hint) = ThemeImportFormat::from_extension(path)
                    {
                        ext_hint
                    } else {
                        detected
                    }
                } else {
                    ThemeImportFormat::from_extension(path).unwrap_or(ThemeImportFormat::Auto)
                }
            }
            explicit => explicit,
        };
        self.import_theme_str_with_format(&raw, effective_format, fallback_name.as_deref())
    }

    /// Resolves `<themes_dir>/<theme_id>.toml` after validating `theme_id` against path traversal.
    pub fn theme_path(themes_dir: &Path, theme_id: &str) -> Result<PathBuf, ThemeError> {
        if !is_valid_theme_id(theme_id) {
            return Err(ThemeError::InvalidThemeId(theme_id.to_string()));
        }
        Ok(themes_dir.join(format!("{theme_id}.toml")))
    }

    /// Loads all built-in themes and merges any valid custom `.toml` themes from `themes_dir`.
    ///
    /// Uses a process-wide `(mtime, len)` + filename-set cache keyed by directory so unchanged
    /// custom theme files are never re-read or re-parsed on repeated `on_config_changed` events
    /// or secondary window activations.
    pub fn load_from_dir(themes_dir: &Path) -> Result<Self, ThemeError> {
        if !themes_dir.exists() {
            invalidate_dir_cache(themes_dir);
            return Ok(Self::with_builtins());
        }
        let entries = std::fs::read_dir(themes_dir).map_err(|source| ThemeError::Io {
            path: themes_dir.to_path_buf(),
            source,
        })?;

        let mut scanned: Vec<(OsString, PathBuf, Option<ThemeFileStamp>)> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let file_name = entry.file_name();
                let is_hidden = file_name.to_str().is_some_and(|n| n.starts_with('.'));
                if is_hidden || path.extension().and_then(|e| e.to_str()) != Some("toml") {
                    return None;
                }
                let stamp = entry
                    .metadata()
                    .or_else(|_| std::fs::metadata(&path))
                    .ok()
                    .map(|meta| ThemeFileStamp::from_metadata(&meta));
                Some((file_name, path, stamp))
            })
            .collect();
        scanned.sort_by(|a, b| a.0.cmp(&b.0));

        let key = dir_cache_key(themes_dir);
        let prior_files = {
            let map = theme_dir_cache()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(cached) = map.get(&key) {
                let exact_match = cached.files.len() == scanned.len()
                    && scanned.iter().all(|(name, _, stamp_opt)| {
                        stamp_opt.is_some_and(|stamp| {
                            stamp.is_cacheable()
                                && cached
                                    .files
                                    .get(name)
                                    .is_some_and(|entry| entry.stamp == stamp)
                        })
                    });
                if exact_match {
                    return Ok(cached.registry.clone());
                }
                Some(cached.files.clone())
            } else {
                None
            }
        };

        let mut registry = Self::with_builtins();
        let mut next_files = BTreeMap::new();
        #[cfg(test)]
        let mut new_reads = 0u64;

        for (file_name, path, stamp_opt) in scanned {
            if let (Some(stamp), Some(prior)) = (stamp_opt, prior_files.as_ref())
                && stamp.is_cacheable()
                && let Some(cached_file) = prior.get(&file_name)
                && cached_file.stamp == stamp
            {
                if let Some(ref palette) = cached_file.palette {
                    registry.upsert_custom(palette.clone());
                }
                next_files.insert(file_name, cached_file.clone());
                continue;
            }

            #[cfg(test)]
            {
                new_reads += 1;
            }
            match std::fs::File::open(&path) {
                Ok(mut file) => {
                    let actual_stamp = file
                        .metadata()
                        .ok()
                        .map(|m| ThemeFileStamp::from_metadata(&m))
                        .or(stamp_opt);
                    let mut raw = String::new();
                    match file.read_to_string(&mut raw) {
                        Ok(_) => match Self::parse_theme_str(&raw) {
                            Ok(theme) => {
                                let custom = registry.upsert_custom(theme);
                                if let Some(stamp) = actual_stamp
                                    && stamp.is_cacheable()
                                {
                                    next_files.insert(
                                        file_name,
                                        CachedThemeFile {
                                            stamp,
                                            palette: Some(custom),
                                        },
                                    );
                                }
                            }
                            Err(err) => {
                                tracing::warn!(
                                    ?err,
                                    path = %path.display(),
                                    "skipping invalid custom theme file"
                                );
                                if let Some(stamp) = actual_stamp
                                    && stamp.is_cacheable()
                                {
                                    next_files.insert(
                                        file_name,
                                        CachedThemeFile {
                                            stamp,
                                            palette: None,
                                        },
                                    );
                                }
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
                Err(err) => {
                    tracing::warn!(
                        ?err,
                        path = %path.display(),
                        "could not read custom theme file"
                    );
                }
            }
        }

        if let Ok(mut map) = theme_dir_cache().lock() {
            #[cfg(test)]
            let prev_reads = map.get(&key).map_or(0, |c| c.total_file_reads);
            map.insert(
                key,
                DirThemeCache {
                    files: next_files,
                    registry: registry.clone(),
                    #[cfg(test)]
                    total_file_reads: prev_reads + new_reads,
                },
            );
        }

        Ok(registry)
    }

    /// Atomically saves a single custom theme (or customized built-in override) as
    /// `<themes_dir>/<id>.toml`.
    pub fn save_custom_theme(
        themes_dir: &Path,
        theme: &ThemePalette,
    ) -> Result<PathBuf, ThemeError> {
        let path = Self::theme_path(themes_dir, &theme.id)?;
        let sanitized = theme.clamped();
        sanitized.validate().map_err(ThemeError::Validation)?;
        let serialized = toml::to_string_pretty(&sanitized)?;
        pawsh_core::fs::atomic_write(&path, serialized.as_bytes()).map_err(|source| {
            ThemeError::Io {
                path: path.clone(),
                source,
            }
        })?;
        invalidate_dir_cache(themes_dir);
        Ok(path)
    }

    /// Removes `<themes_dir>/<theme_id>.toml` from disk if present.
    pub fn delete_custom_theme(themes_dir: &Path, theme_id: &str) -> Result<bool, ThemeError> {
        let path = Self::theme_path(themes_dir, theme_id)?;
        if !path.exists() {
            return Ok(false);
        }
        std::fs::remove_file(&path).map_err(|source| ThemeError::Io { path, source })?;
        invalidate_dir_cache(themes_dir);
        Ok(true)
    }

    /// Synchronizes all custom themes and modified built-in overrides from this registry
    /// to `<themes_dir>/*.toml`, removing stale files for deleted or reset themes.
    pub fn sync_to_dir(&self, themes_dir: &Path) -> Result<Vec<PathBuf>, ThemeError> {
        let custom = self.custom_themes();
        let mut active_ids = HashSet::with_capacity(custom.len());
        let mut saved_paths = Vec::with_capacity(custom.len());
        let mut synced_files = BTreeMap::new();
        let mut cached_reg = Self::with_builtins();

        for theme in custom {
            active_ids.insert(theme.id.clone());
            let path = Self::save_custom_theme(themes_dir, theme)?;
            let custom_palette = cached_reg.upsert_custom(theme.clone());
            if let (Some(file_name), Ok(meta)) = (path.file_name(), std::fs::metadata(&path)) {
                let stamp = ThemeFileStamp::from_metadata(&meta);
                if stamp.is_cacheable() {
                    synced_files.insert(
                        file_name.to_os_string(),
                        CachedThemeFile {
                            stamp,
                            palette: Some(custom_palette),
                        },
                    );
                }
            }
            saved_paths.push(path);
        }

        if themes_dir.exists() {
            let entries = std::fs::read_dir(themes_dir).map_err(|source| ThemeError::Io {
                path: themes_dir.to_path_buf(),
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
                    std::fs::remove_file(&path).map_err(|source| ThemeError::Io {
                        path: path.clone(),
                        source,
                    })?;
                }
            }
            let key = dir_cache_key(themes_dir);
            if let Ok(mut map) = theme_dir_cache().lock() {
                #[cfg(test)]
                let prev_reads = map.get(&key).map_or(0, |c| c.total_file_reads);
                map.insert(
                    key,
                    DirThemeCache {
                        files: synced_files,
                        registry: cached_reg,
                        #[cfg(test)]
                        total_file_reads: prev_reads,
                    },
                );
            }
        } else {
            invalidate_dir_cache(themes_dir);
        }

        saved_paths.sort();
        Ok(saved_paths)
    }

    #[cfg(test)]
    pub(crate) fn cached_file_reads_for_dir(themes_dir: &Path) -> u64 {
        let key = dir_cache_key(themes_dir);
        theme_dir_cache()
            .lock()
            .ok()
            .and_then(|map| map.get(&key).map(|c| c.total_file_reads))
            .unwrap_or(0)
    }

    fn unique_slug_for(&self, name: &str) -> String {
        let base = slugify_theme_id(name);
        if !self.themes.contains_key(&base) && !Self::is_builtin_id(&base) {
            return base;
        }
        let mut suffix = 2u32;
        loop {
            let candidate = format!("{base}-{suffix}");
            if !self.themes.contains_key(&candidate) && !Self::is_builtin_id(&candidate) {
                return candidate;
            }
            suffix += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{RgbColor, ThemeColorSlot, meets_wcag_aa};
    use std::collections::HashSet;
    use tempfile::TempDir;

    struct ThemeSpecExpectation<'a> {
        id: &'a str,
        name: &'a str,
        is_light: bool,
        win_opacity: f32,
        chrome_opacity: f32,
        ui_hex: [&'a str; 10],
        term_hex: [&'a str; 4],
        ansi_hex: [&'a str; 16],
    }

    fn assert_theme_spec(theme: &ThemePalette, exp: &ThemeSpecExpectation<'_>) {
        assert_eq!(theme.id, exp.id);
        assert_eq!(theme.name, exp.name);
        assert_eq!(theme.is_light, exp.is_light);
        assert!(theme.builtin);
        assert!((theme.default_window_opacity - exp.win_opacity).abs() < 1e-6);
        assert!((theme.default_chrome_opacity - exp.chrome_opacity).abs() < 1e-6);
        theme.validate().unwrap();

        for (slot, expected_hex) in ThemeColorSlot::UI_SLOTS.iter().zip(exp.ui_hex.iter()) {
            assert_eq!(
                theme.get_color(*slot).unwrap().to_hex(),
                *expected_hex,
                "theme {} slot {:?}",
                exp.id,
                slot
            );
        }

        for (slot, expected_hex) in ThemeColorSlot::TERMINAL_SLOTS
            .iter()
            .zip(exp.term_hex.iter())
        {
            assert_eq!(
                theme.get_color(*slot).unwrap().to_hex(),
                *expected_hex,
                "theme {} slot {:?}",
                exp.id,
                slot
            );
        }

        for (idx, expected_hex) in exp.ansi_hex.iter().enumerate() {
            assert_eq!(
                theme.ansi.get(u8::try_from(idx).unwrap()).unwrap().to_hex(),
                *expected_hex,
                "theme {} ansi[{idx}]",
                exp.id
            );
        }

        // Every curated theme must satisfy high text contrast (>= WCAG AA, in fact >= 7:1).
        assert!(meets_wcag_aa(theme.colors.text, theme.colors.bg));
        assert!(meets_wcag_aa(theme.colors.term_fg, theme.colors.term_bg));
        assert!(
            theme.terminal_contrast_ratio() >= 7.0,
            "theme {} terminal contrast was {:.2}",
            exp.id,
            theme.terminal_contrast_ratio()
        );
    }

    #[test]
    fn all_eight_builtin_themes_match_design_spec_verbatim() {
        let reg = ThemeRegistry::with_builtins();
        let all = reg.list();
        assert_eq!(all.len(), BUILTIN_THEME_IDS.len());

        let ids: Vec<&str> = all.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, BUILTIN_THEME_IDS);
        let unique: HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), BUILTIN_THEME_IDS.len());

        // 5 curated light themes: Pawsh Porcelain, Tokyo Night Day, Catppuccin Latte, HC Light, HC Desert.
        let light_ids: Vec<&str> = all
            .iter()
            .filter(|t| t.is_light)
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(
            light_ids,
            vec![
                "pawsh-porcelain",
                "tokyo-night-day",
                "catppuccin-latte",
                "pawsh-hc-light",
                "pawsh-hc-desert"
            ]
        );

        // Verify all 4 high-contrast built-ins meet strict WCAG AAA (>= 7.0:1 across text, borders, semantic, selection, chromatic ANSI).
        for hc_id in [
            "pawsh-hc-dark",
            "pawsh-hc-light",
            "pawsh-hc-amber",
            "pawsh-hc-desert",
        ] {
            let theme = reg.get(hc_id).unwrap();
            assert!(theme.high_contrast, "{hc_id} must set high_contrast = true");
            assert!(theme.builtin);
            assert_eq!(theme.default_window_opacity, 1.0);
            assert_eq!(theme.default_chrome_opacity, 1.0);
            theme.validate().unwrap();
            let c = &theme.colors;
            assert!(
                pawsh_core::contrast_ratio(c.text, c.bg) >= 12.0,
                "{hc_id} text/bg"
            );
            assert!(
                pawsh_core::contrast_ratio(c.text_muted, c.bg) >= 7.0,
                "{hc_id} text_muted/bg"
            );
            assert!(
                pawsh_core::contrast_ratio(c.border, c.bg) >= 7.0,
                "{hc_id} border/bg"
            );
            assert!(
                pawsh_core::contrast_ratio(c.accent, c.bg) >= 7.0,
                "{hc_id} accent/bg"
            );
            assert!(
                pawsh_core::contrast_ratio(c.success, c.bg) >= 7.0,
                "{hc_id} success/bg"
            );
            assert!(
                pawsh_core::contrast_ratio(c.warning, c.bg) >= 7.0,
                "{hc_id} warning/bg"
            );
            assert!(
                pawsh_core::contrast_ratio(c.danger, c.bg) >= 7.0,
                "{hc_id} danger/bg"
            );
            assert!(
                pawsh_core::contrast_ratio(c.term_fg, c.term_bg) >= 12.0,
                "{hc_id} term_fg/term_bg"
            );
            assert!(
                pawsh_core::contrast_ratio(c.selection_fg, c.selection_bg) >= 7.0,
                "{hc_id} selection_fg/selection_bg"
            );
            let ansi = theme.ansi.as_array();
            for idx in [1usize, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14] {
                let r = pawsh_core::contrast_ratio(ansi[idx], c.term_bg);
                assert!(r >= 7.0, "{hc_id} ansi[{idx}] contrast {r:.2} < 7.0");
            }
        }

        // Verify the two additional light themes meet WCAG AA and >= 7:1 terminal contrast.
        for extra_light in ["pawsh-porcelain", "tokyo-night-day"] {
            let theme = reg.get(extra_light).unwrap();
            assert!(theme.is_light);
            assert!(theme.builtin);
            theme.validate().unwrap();
            assert!(meets_wcag_aa(theme.colors.text, theme.colors.bg));
            assert!(meets_wcag_aa(theme.colors.term_fg, theme.colors.term_bg));
            assert!(
                theme.terminal_contrast_ratio() >= 7.0,
                "theme {extra_light} terminal contrast was {:.2}",
                theme.terminal_contrast_ratio()
            );
        }

        // 4.1 Pawsh Obsidian
        assert_theme_spec(
            reg.get("pawsh-obsidian").unwrap(),
            &ThemeSpecExpectation {
                id: "pawsh-obsidian",
                name: "Pawsh Obsidian",
                is_light: false,
                win_opacity: 0.82,
                chrome_opacity: 0.78,
                ui_hex: [
                    "#0B0E14", "#111621", "#1A2130", "#2A3449", "#E6EDF7", "#8492AA", "#60A5FA",
                    "#34D399", "#FBBF24", "#F87171",
                ],
                term_hex: ["#0B0E14", "#E6EDF7", "#60A5FA", "#263B5E"],
                ansi_hex: [
                    "#161B26", "#F87171", "#34D399", "#FBBF24", "#60A5FA", "#C084FC", "#22D3EE",
                    "#CBD5E1", "#4B5972", "#FCA5A5", "#6EE7B7", "#FDE68A", "#93C5FD", "#D8B4FE",
                    "#67E8F9", "#F8FAFC",
                ],
            },
        );

        // 4.2 Tokyo Night
        assert_theme_spec(
            reg.get("tokyo-night").unwrap(),
            &ThemeSpecExpectation {
                id: "tokyo-night",
                name: "Tokyo Night",
                is_light: false,
                win_opacity: 0.84,
                chrome_opacity: 0.80,
                ui_hex: [
                    "#1A1B26", "#16161E", "#24283B", "#3B4261", "#C0CAF5", "#787C99", "#7AA2F7",
                    "#9ECE6A", "#E0AF68", "#F7768E",
                ],
                term_hex: ["#1A1B26", "#C0CAF5", "#C0CAF5", "#283457"],
                ansi_hex: [
                    "#15161E", "#F7768E", "#9ECE6A", "#E0AF68", "#7AA2F7", "#BB9AF7", "#7DCFFF",
                    "#A9B1D6", "#414868", "#FF899D", "#9FE044", "#FABA4A", "#8DB0FF", "#C7A9FF",
                    "#A4DAFF", "#C0CAF5",
                ],
            },
        );

        // 4.3 Catppuccin Mocha
        assert_theme_spec(
            reg.get("catppuccin-mocha").unwrap(),
            &ThemeSpecExpectation {
                id: "catppuccin-mocha",
                name: "Catppuccin Mocha",
                is_light: false,
                win_opacity: 0.84,
                chrome_opacity: 0.80,
                ui_hex: [
                    "#1E1E2E", "#181825", "#313244", "#45475A", "#CDD6F4", "#A6ADC8", "#CBA6F7",
                    "#A6E3A1", "#F9E2AF", "#F38BA8",
                ],
                term_hex: ["#1E1E2E", "#CDD6F4", "#F5E0DC", "#45475A"],
                ansi_hex: [
                    "#45475A", "#F38BA8", "#A6E3A1", "#F9E2AF", "#89B4FA", "#F5C2E7", "#94E2D5",
                    "#BAC2DE", "#585B70", "#F38BA8", "#A6E3A1", "#F9E2AF", "#89B4FA", "#F5C2E7",
                    "#94E2D5", "#CDD6F4",
                ],
            },
        );

        // 4.4 Catppuccin Latte (Light)
        assert_theme_spec(
            reg.get("catppuccin-latte").unwrap(),
            &ThemeSpecExpectation {
                id: "catppuccin-latte",
                name: "Catppuccin Latte",
                is_light: true,
                win_opacity: 0.88,
                chrome_opacity: 0.86,
                ui_hex: [
                    "#EFF1F5", "#E6E9EF", "#F7F8FB", "#BCC0CC", "#4C4F69", "#6C6F85", "#8839EF",
                    "#40A02B", "#DF8E1D", "#D20F39",
                ],
                term_hex: ["#EFF1F5", "#4C4F69", "#DC8A78", "#CCD0DA"],
                ansi_hex: [
                    "#5C5F77", "#D20F39", "#40A02B", "#DF8E1D", "#1E66F5", "#EA76CB", "#179299",
                    "#ACB0BE", "#6C6F85", "#D20F39", "#40A02B", "#DF8E1D", "#1E66F5", "#EA76CB",
                    "#179299", "#BCC0CC",
                ],
            },
        );

        // 4.5 Dracula
        assert_theme_spec(
            reg.get("dracula").unwrap(),
            &ThemeSpecExpectation {
                id: "dracula",
                name: "Dracula",
                is_light: false,
                win_opacity: 0.84,
                chrome_opacity: 0.80,
                ui_hex: [
                    "#282A36", "#21222C", "#343746", "#44475A", "#F8F8F2", "#8B94B8", "#BD93F9",
                    "#50FA7B", "#FFB86C", "#FF5555",
                ],
                term_hex: ["#282A36", "#F8F8F2", "#F8F8F2", "#44475A"],
                ansi_hex: [
                    "#21222C", "#FF5555", "#50FA7B", "#F1FA8C", "#BD93F9", "#FF79C6", "#8BE9FD",
                    "#F8F8F2", "#6272A4", "#FF6E6E", "#69FF94", "#FFFFA5", "#D6ACFF", "#FF92DF",
                    "#A4FFFF", "#FFFFFF",
                ],
            },
        );

        // 4.6 Nord
        assert_theme_spec(
            reg.get("nord").unwrap(),
            &ThemeSpecExpectation {
                id: "nord",
                name: "Nord",
                is_light: false,
                win_opacity: 0.84,
                chrome_opacity: 0.80,
                ui_hex: [
                    "#2E3440", "#272C36", "#3B4252", "#4C566A", "#ECEFF4", "#9AA5B8", "#88C0D0",
                    "#A3BE8C", "#EBCB8B", "#BF616A",
                ],
                term_hex: ["#2E3440", "#D8DEE9", "#D8DEE9", "#434C5E"],
                ansi_hex: [
                    "#3B4252", "#BF616A", "#A3BE8C", "#EBCB8B", "#81A1C1", "#B48EAD", "#88C0D0",
                    "#E5E9F0", "#4C566A", "#BF616A", "#A3BE8C", "#EBCB8B", "#81A1C1", "#B48EAD",
                    "#8FBCBB", "#ECEFF4",
                ],
            },
        );

        // 4.7 Rosé Pine
        assert_theme_spec(
            reg.get("rose-pine").unwrap(),
            &ThemeSpecExpectation {
                id: "rose-pine",
                name: "Rosé Pine",
                is_light: false,
                win_opacity: 0.84,
                chrome_opacity: 0.80,
                ui_hex: [
                    "#191724", "#1F1D2E", "#26233A", "#403D52", "#E0DEF4", "#908CAA", "#EBBCBA",
                    "#9CCFD8", "#F6C177", "#EB6F92",
                ],
                term_hex: ["#191724", "#E0DEF4", "#EBBCBA", "#403D52"],
                ansi_hex: [
                    "#26233A", "#EB6F92", "#31748F", "#F6C177", "#9CCFD8", "#C4A7E7", "#EBBCBA",
                    "#E0DEF4", "#6E6A86", "#EB6F92", "#31748F", "#F6C177", "#9CCFD8", "#C4A7E7",
                    "#EBBCBA", "#E0DEF4",
                ],
            },
        );

        // 4.8 Gruvbox Dark
        assert_theme_spec(
            reg.get("gruvbox-dark").unwrap(),
            &ThemeSpecExpectation {
                id: "gruvbox-dark",
                name: "Gruvbox Dark",
                is_light: false,
                win_opacity: 0.85,
                chrome_opacity: 0.82,
                ui_hex: [
                    "#282828", "#1D2021", "#3C3836", "#504945", "#EBDBB2", "#A89984", "#FE8019",
                    "#B8BB26", "#FABD2F", "#FB4934",
                ],
                term_hex: ["#282828", "#EBDBB2", "#EBDBB2", "#504945"],
                ansi_hex: [
                    "#282828", "#CC241D", "#98971A", "#D79921", "#458588", "#B16286", "#689D6A",
                    "#A89984", "#928374", "#FB4934", "#B8BB26", "#FABD2F", "#83A598", "#D3869B",
                    "#8EC07C", "#EBDBB2",
                ],
            },
        );
    }

    #[test]
    fn theme_toml_and_json_roundtrip_for_all_builtins() {
        let reg = ThemeRegistry::with_builtins();
        for id in BUILTIN_THEME_IDS {
            let expected = reg.get(id).unwrap();

            let toml_text = reg.export_theme_toml(id).unwrap();
            let from_toml: ThemePalette = toml::from_str(&toml_text).unwrap();
            assert_eq!(&from_toml, expected, "TOML roundtrip failed for {id}");

            let json_text = reg.export_theme_json(id).unwrap();
            let from_json: ThemePalette = serde_json::from_str(&json_text).unwrap();
            assert_eq!(&from_json, expected, "JSON roundtrip failed for {id}");
        }
        assert!(matches!(
            reg.export_theme_toml("nonexistent"),
            Err(ThemeError::NotFound(_))
        ));
    }

    #[test]
    fn duplicate_customize_reset_and_delete_custom() {
        let mut reg = ThemeRegistry::with_builtins();

        let copy1 = reg.duplicate_theme("tokyo-night", "Tokyo Neon").unwrap();
        assert_eq!(copy1.id, "tokyo-neon");
        assert_eq!(copy1.name, "Tokyo Neon");
        assert!(!copy1.builtin);
        assert_eq!(copy1.colors, reg.get("tokyo-night").unwrap().colors);

        let copy2 = reg.duplicate_theme("tokyo-night", "Tokyo Neon").unwrap();
        assert_eq!(copy2.id, "tokyo-neon-2");

        let neon_pink = RgbColor::from_u32(0xFF2A85);
        let customized = copy1.with_color_override(ThemeColorSlot::Accent, neon_pink);
        reg.upsert_custom(customized);
        assert_eq!(reg.get("tokyo-neon").unwrap().colors.accent, neon_pink);

        let modified_builtin = reg
            .get("pawsh-obsidian")
            .unwrap()
            .with_color_override(ThemeColorSlot::Ansi(4), neon_pink);
        reg.upsert_custom(modified_builtin);
        assert!(reg.is_modified_builtin("pawsh-obsidian"));
        assert_eq!(reg.get("pawsh-obsidian").unwrap().ansi.blue, neon_pink);
        assert!(!reg.delete_custom("pawsh-obsidian"));
        assert!(reg.get("pawsh-obsidian").is_some());

        let restored = reg.reset_to_builtin("pawsh-obsidian").unwrap();
        assert!(restored.builtin);
        assert!(!reg.is_modified_builtin("pawsh-obsidian"));
        assert_eq!(restored.ansi.blue, RgbColor::from_u32(0x60A5FA));

        assert!(reg.reset_to_builtin("tokyo-neon").is_none());

        assert!(reg.delete_custom("tokyo-neon"));
        assert!(!reg.delete_custom("tokyo-neon"));
        assert!(reg.get("tokyo-neon").is_none());

        assert_eq!(reg.get_or_default("deleted-id").id, "pawsh-obsidian");
    }

    #[test]
    fn import_theme_str_auto_detects_json_and_toml_and_validates() {
        let mut source = ThemeRegistry::with_builtins();
        let custom = source
            .duplicate_theme("nord", "Arctic Glass")
            .unwrap()
            .with_color_override(ThemeColorSlot::Accent, RgbColor::from_u32(0x00E5FF));
        source.upsert_custom(custom.clone());

        let toml_export = source.export_theme_toml(&custom.id).unwrap();
        let json_export = source.export_theme_json(&custom.id).unwrap();

        let mut target_toml = ThemeRegistry::with_builtins();
        let imported_toml = target_toml.import_theme_str(&toml_export).unwrap();
        assert_eq!(imported_toml.id, "arctic-glass");
        assert_eq!(imported_toml.colors.accent, RgbColor::from_u32(0x00E5FF));
        assert!(!imported_toml.builtin);

        let mut target_json = ThemeRegistry::with_builtins();
        let imported_json = target_json.import_theme_str(&json_export).unwrap();
        assert_eq!(imported_json, imported_toml);

        let minimal_json = r##"{
            "name": "Midnight Mint",
            "is_light": false,
            "colors": {
                "bg": "#0D1117",
                "surface": "#161B22",
                "elevated": "#21262D",
                "border": "#30363D",
                "text": "#F0F6FC",
                "text_muted": "#8B949E",
                "accent": "#3FB950",
                "success": "#3FB950",
                "warning": "#D29922",
                "danger": "#F85149",
                "term_bg": "#0D1117",
                "term_fg": "#F0F6FC",
                "cursor": "#3FB950",
                "selection": "#1F3A2B"
            },
            "ansi": {
                "black": "#0D1117",
                "red": "#F85149",
                "green": "#3FB950",
                "yellow": "#D29922",
                "blue": "#58A6FF",
                "magenta": "#BC8CFF",
                "cyan": "#39C5CF",
                "white": "#B1BAC4",
                "bright_black": "#6E7681",
                "bright_red": "#FFA198",
                "bright_green": "#56D364",
                "bright_yellow": "#E3B341",
                "bright_blue": "#79C0FF",
                "bright_magenta": "#D2A8FF",
                "bright_cyan": "#56D4DD",
                "bright_white": "#F0F6FC"
            }
        }"##;
        let imported_min = target_json.import_theme_str(minimal_json).unwrap();
        assert_eq!(imported_min.id, "midnight-mint");
        assert_eq!(
            imported_min.colors.selection_bg,
            RgbColor::from_u32(0x1F3A2B)
        );
        assert_eq!(
            imported_min.colors.cursor_text,
            RgbColor::from_u32(0x0D1117)
        );
        assert_eq!(
            imported_min.colors.selection_fg,
            RgbColor::from_u32(0xF0F6FC)
        );

        let bad_hex_json = minimal_json.replace("#3FB950", "#ZZZZZZ");
        let _ = target_json.import_theme_str(&bad_hex_json).unwrap_err();

        let bad_hex_toml = toml_export.replace("#00E5FF", "#12345");
        let _ = target_toml.import_theme_str(&bad_hex_toml).unwrap_err();

        let bad_id_toml = toml_export.replace("arctic-glass", "../evil");
        assert!(matches!(
            target_toml.import_theme_str(&bad_id_toml),
            Err(ThemeError::Validation(_))
        ));

        assert!(matches!(
            target_toml.import_theme_str("   "),
            Err(ThemeError::Validation(_))
        ));
        let bad_opacity_toml = toml_export.replace(
            "default_window_opacity = 0.84",
            "default_window_opacity = 1.5",
        );
        assert!(matches!(
            target_toml.import_theme_str(&bad_opacity_toml),
            Err(ThemeError::Validation(_))
        ));
    }

    #[test]
    fn custom_themes_and_modified_builtins_persist_and_sync_to_disk() {
        let dir = TempDir::new().unwrap();
        let themes_dir = dir.path().join("themes");

        let mut registry = ThemeRegistry::with_builtins();
        let custom = registry
            .duplicate_theme("gruvbox-dark", "Gruvbox Sunset")
            .unwrap()
            .with_color_override(ThemeColorSlot::Accent, RgbColor::from_u32(0xFF5E5B));
        registry.upsert_custom(custom);

        let modded_dracula = registry
            .get("dracula")
            .unwrap()
            .with_color_override(ThemeColorSlot::Cursor, RgbColor::from_u32(0x50FA7B));
        registry.upsert_custom(modded_dracula);

        let saved_paths = registry.sync_to_dir(&themes_dir).unwrap();
        assert_eq!(saved_paths.len(), 2);
        assert!(themes_dir.join("gruvbox-sunset.toml").exists());
        assert!(themes_dir.join("dracula.toml").exists());

        let reloaded = ThemeRegistry::load_from_dir(&themes_dir).unwrap();
        assert_eq!(reloaded.list().len(), BUILTIN_THEME_IDS.len() + 1);
        assert_eq!(
            reloaded.get("gruvbox-sunset").unwrap().colors.accent,
            RgbColor::from_u32(0xFF5E5B)
        );
        assert_eq!(
            reloaded.get("dracula").unwrap().colors.cursor,
            RgbColor::from_u32(0x50FA7B)
        );
        assert!(reloaded.is_modified_builtin("dracula"));

        registry.reset_to_builtin("dracula").unwrap();
        assert!(registry.delete_custom("gruvbox-sunset"));
        let saved_after_reset = registry.sync_to_dir(&themes_dir).unwrap();
        assert_eq!(saved_after_reset, [] as [PathBuf; 0]);
        assert!(!themes_dir.join("gruvbox-sunset.toml").exists());
        assert!(!themes_dir.join("dracula.toml").exists());

        let reloaded_clean = ThemeRegistry::load_from_dir(&themes_dir).unwrap();
        assert_eq!(reloaded_clean.list().len(), BUILTIN_THEME_IDS.len());
        assert!(!reloaded_clean.is_modified_builtin("dracula"));
        assert_eq!(
            reloaded_clean.get("dracula").unwrap().colors.cursor,
            RgbColor::from_u32(0xF8F8F2)
        );
    }

    #[test]
    fn corrupt_theme_file_is_skipped_gracefully_and_path_traversal_rejected() {
        let dir = TempDir::new().unwrap();
        let themes_dir = dir.path().join("themes");
        std::fs::create_dir_all(&themes_dir).unwrap();
        std::fs::write(themes_dir.join("broken.toml"), "not valid = [[[").unwrap();

        let mut reg = ThemeRegistry::with_builtins();
        let valid = reg.duplicate_theme("nord", "Nord Ice").unwrap();
        ThemeRegistry::save_custom_theme(&themes_dir, &valid).unwrap();

        let loaded = ThemeRegistry::load_from_dir(&themes_dir).unwrap();
        assert_eq!(loaded.list().len(), BUILTIN_THEME_IDS.len() + 1);
        assert!(loaded.get("nord-ice").is_some());

        let mut bad_theme = valid;
        bad_theme.id = "../escape".to_string();
        assert!(matches!(
            ThemeRegistry::save_custom_theme(&themes_dir, &bad_theme),
            Err(ThemeError::InvalidThemeId(_))
        ));
        assert!(matches!(
            ThemeRegistry::delete_custom_theme(&themes_dir, "../escape"),
            Err(ThemeError::InvalidThemeId(_))
        ));
    }

    fn assert_wcag_ui_chrome_legible(theme: &ThemePalette, label: &str) {
        assert!(theme.validate().is_ok(), "{label}: theme failed validation");
        for (slot_name, fg) in [
            ("text", theme.colors.text),
            ("text_muted", theme.colors.text_muted),
            ("accent", theme.colors.accent),
            ("success", theme.colors.success),
            ("warning", theme.colors.warning),
            ("danger", theme.colors.danger),
        ] {
            let r_bg = pawsh_core::contrast_ratio(fg, theme.colors.bg);
            let r_surf = pawsh_core::contrast_ratio(fg, theme.colors.surface);
            assert!(
                r_bg >= WCAG_AA_MIN_RATIO && r_surf >= WCAG_AA_MIN_RATIO,
                "{label}: slot {slot_name} contrast bg={r_bg:.2} surface={r_surf:.2} (< 4.5)"
            );
        }
        assert!(
            pawsh_core::contrast_ratio(theme.colors.text, theme.colors.elevated)
                >= WCAG_AA_MIN_RATIO,
            "{label}: text vs elevated contrast below WCAG AA"
        );
        assert!(
            pawsh_core::contrast_ratio(theme.colors.selection_fg, theme.colors.selection_bg)
                >= WCAG_AA_MIN_RATIO,
            "{label}: selection fg/bg contrast below WCAG AA"
        );
    }

    #[test]
    fn community_importer_iterm2_dark_and_light_xml_plist() {
        let dark_plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Ansi 0 Color</key>
    <dict>
        <key>Red Component</key><real>0.1294117647</real>
        <key>Green Component</key><real>0.1333333333</real>
        <key>Blue Component</key><real>0.1725490196</real>
    </dict>
    <key>Ansi 1 Color</key>
    <dict>
        <key>Red Component</key><real>1</real>
        <key>Green Component</key><real>0.3333333333</real>
        <key>Blue Component</key><real>0.3333333333</real>
    </dict>
    <key>Ansi 2 Color</key>
    <dict>
        <key>Red Component</key><real>0.3137254902</real>
        <key>Green Component</key><real>0.9803921569</real>
        <key>Blue Component</key><real>0.4823529412</real>
    </dict>
    <key>Ansi 4 Color</key>
    <dict>
        <key>Red Component</key><real>0.7411764706</real>
        <key>Green Component</key><real>0.5764705882</real>
        <key>Blue Component</key><real>0.9764705882</real>
    </dict>
    <key>Ansi 15 Color</key>
    <dict>
        <key>Red Component</key><integer>1</integer>
        <key>Green Component</key><integer>1</integer>
        <key>Blue Component</key><integer>1</integer>
    </dict>
    <key>Background Color</key>
    <dict>
        <key>Color Space</key><string>sRGB</string>
        <key>Red Component</key><real>0.1568627451</real>
        <key>Green Component</key><real>0.1647058824</real>
        <key>Blue Component</key><real>0.2117647059</real>
    </dict>
    <key>Foreground Color</key>
    <dict>
        <key>Red Component</key><real>0.9725490196</real>
        <key>Green Component</key><real>0.9725490196</real>
        <key>Blue Component</key><real>0.9490196078</real>
    </dict>
    <key>Cursor Color</key>
    <dict>
        <key>Red Component</key><real>0.9725490196</real>
        <key>Green Component</key><real>0.9725490196</real>
        <key>Blue Component</key><real>0.9490196078</real>
    </dict>
    <key>Selection Color</key>
    <dict>
        <key>Red Component</key><real>0.2666666667</real>
        <key>Green Component</key><real>0.2784313725</real>
        <key>Blue Component</key><real>0.3529411765</real>
    </dict>
</dict>
</plist>"#;

        let mut reg = ThemeRegistry::with_builtins();
        let report = reg
            .import_theme_str_with_format(dark_plist, ThemeImportFormat::Auto, Some("Dracula Pro"))
            .unwrap();
        assert_eq!(report.detected_format, ThemeImportFormat::Iterm2);
        assert!(!report.palette.is_light);
        assert_eq!(report.palette.name, "Dracula Pro");
        assert_eq!(report.palette.colors.term_bg, RgbColor::from_u32(0x282A36));
        assert_eq!(report.palette.colors.term_fg, RgbColor::from_u32(0xF8F8F2));
        assert_eq!(report.palette.ansi.bright_white, RgbColor::WHITE);
        assert_eq!(report.warnings, [] as [ContrastWarningKind; 0]);
        assert_wcag_ui_chrome_legible(&report.palette, "iterm2-dark");

        // Light iTerm2 plist with pastel ANSI yellow/green that require WCAG darkening on light chrome.
        let light_plist = r#"<plist version="1.0"><dict>
            <key>Background Color</key><dict>
                <key>Red Component</key><real>0.992</real>
                <key>Green Component</key><real>0.965</real>
                <key>Blue Component</key><real>0.890</real>
            </dict>
            <key>Foreground Color</key><dict>
                <key>Red Component</key><real>0.12</real>
                <key>Green Component</key><real>0.15</real>
                <key>Blue Component</key><real>0.18</real>
            </dict>
            <key>Ansi 3 Color</key><dict>
                <key>Red Component</key><real>0.98</real>
                <key>Green Component</key><real>0.90</real>
                <key>Blue Component</key><real>0.30</real>
            </dict>
            <key>Ansi 4 Color</key><dict>
                <key>Red Component</key><real>0.65</real>
                <key>Green Component</key><real>0.85</real>
                <key>Blue Component</key><real>1.0</real>
            </dict>
        </dict></plist>"#;
        let light_report = reg
            .import_theme_str_with_format(
                light_plist,
                ThemeImportFormat::Auto,
                Some("Solarized Cream"),
            )
            .unwrap();
        assert!(light_report.palette.is_light);
        assert!(
            !light_report.adjusted_slots.is_empty(),
            "pastel light ANSI accent/warning should be WCAG-adjusted for light chrome"
        );
        assert_wcag_ui_chrome_legible(&light_report.palette, "iterm2-light");
    }

    #[test]
    fn community_importer_alacritty_toml_supports_hash_and_0x_hex() {
        let alacritty = r##"
# Name: Kanagawa Wave
[colors.primary]
background = "0x1f1f28"
foreground = "#dcd7ba"

[colors.cursor]
text = "CellBackground"
cursor = "#c8c093"

[colors.selection]
text = "CellForeground"
background = "#2d4f67"

[colors.normal]
black = "#090618"
red = "#c34043"
green = "#76946a"
yellow = "#c0a36e"
blue = "#7e9cd8"
magenta = "#957fb8"
cyan = "#6a9589"
white = "#c8c093"

[colors.bright]
black = "#727169"
red = "#e82424"
green = "#98bb6c"
yellow = "#e6c384"
blue = "#7fb4ca"
magenta = "#938aa9"
cyan = "#7aa89f"
white = "#dcd7ba"
"##;
        let mut reg = ThemeRegistry::with_builtins();
        let report = reg
            .import_theme_str_with_format(alacritty, ThemeImportFormat::Auto, None)
            .unwrap();
        assert_eq!(report.detected_format, ThemeImportFormat::AlacrittyToml);
        assert_eq!(report.palette.name, "Kanagawa Wave");
        assert_eq!(report.palette.id, "kanagawa-wave");
        assert_eq!(report.palette.colors.term_bg, RgbColor::from_u32(0x1F1F28));
        assert_eq!(
            report.palette.colors.cursor_text,
            RgbColor::from_u32(0x1F1F28)
        );
        assert_eq!(report.palette.ansi.red, RgbColor::from_u32(0xC34043));
        assert_eq!(
            report.palette.ansi.bright_cyan,
            RgbColor::from_u32(0x7AA89F)
        );
        assert_wcag_ui_chrome_legible(&report.palette, "alacritty-dark");
    }

    #[test]
    fn community_importer_kitty_conf_handles_comments_and_all_16_colors() {
        let kitty = r"
## name: Everforest Light
background #fdf6e3 # warm paper
foreground #5c6a72
cursor #5c6a72
cursor_text_color background
selection_background #eaedc8
selection_foreground #5c6a72
url_color #3a94c5
color0 #5c6a72
color1 #f85552
color2 #8da101
color3 #dfa000
color4 #3a94c5
color5 #df69ba
color6 #35a77c
color7 #dfddc8
color8 #829181
color9 #f85552
color10 #8da101
color11 #dfa000
color12 #3a94c5
color13 #df69ba
color14 #35a77c
color15 #f4f0d9
";
        let mut reg = ThemeRegistry::with_builtins();
        let report = reg
            .import_theme_str_with_format(kitty, ThemeImportFormat::Auto, None)
            .unwrap();
        assert_eq!(report.detected_format, ThemeImportFormat::KittyConf);
        assert_eq!(report.palette.name, "Everforest Light");
        assert!(report.palette.is_light);
        assert_eq!(report.palette.colors.term_bg, RgbColor::from_u32(0xFDF6E3));
        assert_eq!(report.palette.colors.term_fg, RgbColor::from_u32(0x5C6A72));
        assert_eq!(report.palette.ansi.cyan, RgbColor::from_u32(0x35A77C));
        assert_eq!(
            report.palette.ansi.bright_white,
            RgbColor::from_u32(0xF4F0D9)
        );
        assert_wcag_ui_chrome_legible(&report.palette, "kitty-light");
    }

    #[test]
    fn community_importer_base16_yaml_supports_quoted_unquoted_and_hash_hex() {
        let base16 = r##"
scheme: "OneDark Pro"
author: "Lalit Magant"
base00: "282c34"
base01: '#353b45'
base02: 3e4451 # inline comment
base03: "#545862"
base04: "565c64"
base05: "#abb2bf"
base06: "b6bdca"
base07: "c8ccd4"
base08: "e06c75"
base09: "d19a66"
base0A: "e5c07b"
base0B: "98c379"
base0C: "56b6c2"
base0D: "61afef"
base0E: "c678dd"
base0F: "be5046"
"##;
        let mut reg = ThemeRegistry::with_builtins();
        let report = reg
            .import_theme_str_with_format(base16, ThemeImportFormat::Auto, None)
            .unwrap();
        assert_eq!(report.detected_format, ThemeImportFormat::Base16Yaml);
        assert_eq!(report.palette.name, "OneDark Pro");
        assert!(!report.palette.is_light);
        assert_eq!(report.palette.colors.term_bg, RgbColor::from_u32(0x282C34));
        assert_eq!(report.palette.colors.term_fg, RgbColor::from_u32(0xABB2BF));
        assert_eq!(report.palette.colors.surface, RgbColor::from_u32(0x353B45));
        assert_eq!(report.palette.ansi.blue, RgbColor::from_u32(0x61AFEF));
        assert_wcag_ui_chrome_legible(&report.palette, "base16-dark");
    }

    #[test]
    fn community_importer_windows_terminal_json_and_low_contrast_warning() {
        let wt_json = r##"{
            "name": "Campbell Powershell",
            "background": "#012456",
            "foreground": "#CCCCCC",
            "cursorColor": "#FFFFFF",
            "selectionBackground": "#FFFFFF",
            "black": "#0C0C0C",
            "red": "#C50F1F",
            "green": "#13A10E",
            "yellow": "#C19C00",
            "blue": "#0037DA",
            "purple": "#881798",
            "cyan": "#3A96DD",
            "white": "#CCCCCC",
            "brightBlack": "#767676",
            "brightRed": "#E74856",
            "brightGreen": "#16C60C",
            "brightYellow": "#F9F1A5",
            "brightBlue": "#3B78FF",
            "brightPurple": "#B4009E",
            "brightCyan": "#61D6D6",
            "brightWhite": "#F2F2F2"
        }"##;
        let mut reg = ThemeRegistry::with_builtins();
        let report = reg
            .import_theme_str_with_format(wt_json, ThemeImportFormat::Auto, None)
            .unwrap();
        assert_eq!(
            report.detected_format,
            ThemeImportFormat::WindowsTerminalJson
        );
        assert_eq!(report.palette.name, "Campbell Powershell");
        assert_eq!(report.palette.colors.term_bg, RgbColor::from_u32(0x012456));
        assert_eq!(report.palette.ansi.magenta, RgbColor::from_u32(0x881798));
        assert_wcag_ui_chrome_legible(&report.palette, "wt-dark");

        // Low-contrast imported terminal fg/bg emits a WCAG contrast warning while keeping UI text AA!
        let low_contrast_wt = r##"{
            "name": "Foggy Gray",
            "background": "#333333",
            "foreground": "#555555"
        }"##;
        let low_report = reg
            .import_theme_str_with_format(low_contrast_wt, ThemeImportFormat::Auto, None)
            .unwrap();
        assert!(
            low_report
                .warnings
                .iter()
                .any(|w| matches!(w, ContrastWarningKind::LowTerminalContrast { .. })),
            "expected LowTerminalContrast warning for #555555 on #333333"
        );
        assert_ne!(low_report.contrast_warnings, [] as [String; 0]);
        assert_wcag_ui_chrome_legible(&low_report.palette, "wt-low-contrast");
    }

    #[test]
    fn import_theme_file_uses_filename_fallback_for_nameless_formats() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("nordic_frost.conf");
        std::fs::write(
            &path,
            "background #2e3440\nforeground #d8dee9\ncolor4 #81a1c1\n",
        )
        .unwrap();

        let mut reg = ThemeRegistry::with_builtins();
        let report = reg
            .import_theme_file(&path, ThemeImportFormat::Auto)
            .unwrap();
        assert_eq!(report.detected_format, ThemeImportFormat::KittyConf);
        assert_eq!(report.palette.name, "nordic frost");
        assert_eq!(report.palette.id, "nordic-frost");
        assert!(reg.get("nordic-frost").is_some());
        assert_wcag_ui_chrome_legible(&report.palette, "file-kitty");
    }

    #[test]
    fn load_from_dir_caches_unchanged_files_and_incrementally_reloads_changes() {
        let dir = TempDir::new().unwrap();
        let themes_dir = dir.path().join("themes");

        let mut seed = ThemeRegistry::with_builtins();
        let alpha = seed
            .duplicate_theme("nord", "Alpha Mist")
            .unwrap()
            .with_color_override(ThemeColorSlot::Accent, RgbColor::from_u32(0x11AAEE));
        let beta = seed
            .duplicate_theme("dracula", "Beta Glow")
            .unwrap()
            .with_color_override(ThemeColorSlot::Accent, RgbColor::from_u32(0xFF44AA));
        ThemeRegistry::save_custom_theme(&themes_dir, &alpha).unwrap();
        ThemeRegistry::save_custom_theme(&themes_dir, &beta).unwrap();

        // First scan reads both custom theme files.
        let reg1 = ThemeRegistry::load_from_dir(&themes_dir).unwrap();
        assert_eq!(
            reg1.get("alpha-mist").unwrap().colors.accent,
            RgbColor::from_u32(0x11AAEE)
        );
        assert_eq!(
            reg1.get("beta-glow").unwrap().colors.accent,
            RgbColor::from_u32(0xFF44AA)
        );
        let reads_after_first = ThemeRegistry::cached_file_reads_for_dir(&themes_dir);
        assert_eq!(reads_after_first, 2);

        // Subsequent scans (e.g. on_config_changed or secondary window) hit cache with 0 reads.
        let reg2 = ThemeRegistry::load_from_dir(&themes_dir).unwrap();
        assert_eq!(reg2.len(), reg1.len());
        assert_eq!(
            ThemeRegistry::cached_file_reads_for_dir(&themes_dir),
            reads_after_first,
            "unchanged directory must not re-read custom theme files"
        );

        // Adding a 3rd file reads ONLY the 1 new file.
        let gamma = seed
            .duplicate_theme("tokyo-night", "Gamma Wave")
            .unwrap()
            .with_color_override(ThemeColorSlot::Accent, RgbColor::from_u32(0x22DD88));
        let gamma_toml = toml::to_string_pretty(&gamma.clamped()).unwrap();
        std::fs::write(themes_dir.join("gamma-wave.toml"), gamma_toml).unwrap();

        let reg3 = ThemeRegistry::load_from_dir(&themes_dir).unwrap();
        assert!(reg3.get("gamma-wave").is_some());
        assert_eq!(
            ThemeRegistry::cached_file_reads_for_dir(&themes_dir),
            reads_after_first + 1,
            "adding one file must read only that new file"
        );

        // Modifying 1 file (different byte length) re-reads ONLY that 1 file.
        let mut modified_alpha = alpha;
        modified_alpha.name = "Alpha Mist Extended Name".to_string();
        modified_alpha = modified_alpha
            .with_color_override(ThemeColorSlot::Accent, RgbColor::from_u32(0x3366FF));
        let alpha_toml = toml::to_string_pretty(&modified_alpha.clamped()).unwrap();
        std::fs::write(themes_dir.join("alpha-mist.toml"), alpha_toml).unwrap();

        let reg4 = ThemeRegistry::load_from_dir(&themes_dir).unwrap();
        assert_eq!(
            reg4.get("alpha-mist").unwrap().colors.accent,
            RgbColor::from_u32(0x3366FF)
        );
        assert_eq!(
            ThemeRegistry::cached_file_reads_for_dir(&themes_dir),
            reads_after_first + 2,
            "modifying one file must re-read only that changed file"
        );

        // Deleting a file removes it without re-reading remaining unchanged files.
        std::fs::remove_file(themes_dir.join("beta-glow.toml")).unwrap();
        let reg5 = ThemeRegistry::load_from_dir(&themes_dir).unwrap();
        assert!(reg5.get("beta-glow").is_none());
        assert!(reg5.get("alpha-mist").is_some());
        assert!(reg5.get("gamma-wave").is_some());
        assert_eq!(
            ThemeRegistry::cached_file_reads_for_dir(&themes_dir),
            reads_after_first + 2,
            "deleting a file must not re-read remaining unchanged files"
        );
    }

    #[test]
    fn all_builtin_themes_tab_and_segmented_hover_states_meet_wcag_contrast() {
        use pawsh_core::SurfaceStyle;
        use pawsh_ui::components::SegmentedPillStyle;
        use pawsh_ui::{
            ResolvedTheme, composite_hsla_over, hsla_contrast_ratio, hsla_relative_luminance,
            resolve_nav_rail_colors, resolve_segmented_colors, resolve_segmented_option_colors,
            resolve_tab_pill_colors,
        };

        let builtins = all_builtins();
        assert_eq!(builtins.len(), BUILTIN_THEME_IDS.len());

        let mut hc_names: Vec<String> = builtins
            .iter()
            .filter(|t| t.high_contrast)
            .map(|t| t.name.clone())
            .collect();
        hc_names.sort();
        assert_eq!(
            hc_names,
            vec![
                "High Contrast Amber",
                "High Contrast Dark",
                "High Contrast Desert",
                "High Contrast Light",
            ],
            "expected all 4 WCAG AAA High-Contrast built-in themes"
        );

        let surfaces = [
            ("opaque", SurfaceStyle::core_opaque()),
            ("acrylic", SurfaceStyle::acrylic_default()),
        ];

        for palette in &builtins {
            let min_ratio = if palette.high_contrast { 7.0 } else { 4.5 };

            for (surf_label, surf_style) in &surfaces {
                let resolved = ResolvedTheme::resolve(palette, surf_style);
                let ct = &resolved.components;
                let backdrops = [("surface", ct.surface.alpha(1.0)), ("bg", ct.bg.alpha(1.0))];

                for pill_style in [SegmentedPillStyle::Elevated, SegmentedPillStyle::Accent] {
                    let seg = resolve_segmented_colors(ct, pill_style, false);

                    // Guard against opaque fg-on-fg hover fills like `.alpha(0.85)` on translucent
                    // white/dark ink tokens.
                    if !palette.high_contrast {
                        assert!(
                            seg.unselected_hover_bg.a <= 0.25,
                            "[{} {surf_label} {pill_style:?}] hover bg alpha {} too opaque",
                            palette.name,
                            seg.unselected_hover_bg.a
                        );
                    }

                    for (bd_name, backdrop) in backdrops {
                        let track_bg = composite_hsla_over(seg.track_bg, backdrop);
                        let hover_bg = composite_hsla_over(seg.unselected_hover_bg, track_bg);
                        let pressed_bg = composite_hsla_over(seg.unselected_pressed_bg, track_bg);
                        let pill_bg = composite_hsla_over(seg.pill_bg, track_bg);
                        let hover_lum = hsla_relative_luminance(hover_bg);

                        if palette.is_light {
                            assert!(
                                hover_lum > 0.50,
                                "[{} {surf_label} {pill_style:?} {bd_name}] light hover bg inverted dark (lum={hover_lum:.3})",
                                palette.name
                            );
                        } else {
                            assert!(
                                hover_lum < 0.30,
                                "[{} {surf_label} {pill_style:?} {bd_name}] dark hover bg inverted bright (lum={hover_lum:.3})",
                                palette.name
                            );
                        }

                        let hover_c = hsla_contrast_ratio(
                            composite_hsla_over(seg.unselected_hover_fg, hover_bg),
                            hover_bg,
                        );
                        assert!(
                            hover_c >= min_ratio,
                            "[{} {surf_label} {pill_style:?} {bd_name}] unselected hover contrast {hover_c:.2} < {min_ratio}",
                            palette.name
                        );

                        let pressed_c = hsla_contrast_ratio(
                            composite_hsla_over(seg.unselected_hover_fg, pressed_bg),
                            pressed_bg,
                        );
                        assert!(
                            pressed_c >= min_ratio,
                            "[{} {surf_label} {pill_style:?} {bd_name}] unselected pressed contrast {pressed_c:.2} < {min_ratio}",
                            palette.name
                        );

                        let sel_c = hsla_contrast_ratio(
                            composite_hsla_over(seg.selected_fg, pill_bg),
                            pill_bg,
                        );
                        assert!(
                            sel_c >= min_ratio,
                            "[{} {surf_label} {pill_style:?} {bd_name}] selected contrast {sel_c:.2} < {min_ratio}",
                            palette.name
                        );

                        let sel_hover_bg = composite_hsla_over(seg.selected_hover_bg, pill_bg);
                        let sel_hover_c = hsla_contrast_ratio(
                            composite_hsla_over(seg.selected_hover_fg, sel_hover_bg),
                            sel_hover_bg,
                        );
                        assert!(
                            sel_hover_c >= min_ratio,
                            "[{} {surf_label} {pill_style:?} {bd_name}] selected hover contrast {sel_hover_c:.2} < {min_ratio}",
                            palette.name
                        );

                        if palette.high_contrast {
                            let unsel_c = hsla_contrast_ratio(
                                composite_hsla_over(seg.unselected_fg, track_bg),
                                track_bg,
                            );
                            assert!(
                                unsel_c >= 7.0,
                                "[{} {surf_label} {pill_style:?} {bd_name}] HC unselected contrast {unsel_c:.2} < 7.0",
                                palette.name
                            );
                        }
                    }
                }

                // SegmentedOption, TabPill, and NavRailItem across all 14 built-in themes
                let opt = resolve_segmented_option_colors(ct, false);
                let tab = resolve_tab_pill_colors(ct);
                let nav = resolve_nav_rail_colors(ct, false);

                for (bd_name, backdrop) in backdrops {
                    let opt_hov = composite_hsla_over(opt.unselected_hover_bg, backdrop);
                    let opt_sel = composite_hsla_over(opt.selected_bg, backdrop);
                    assert!(
                        hsla_contrast_ratio(
                            composite_hsla_over(opt.unselected_hover_fg, opt_hov),
                            opt_hov
                        ) >= min_ratio,
                        "[{} {surf_label} {bd_name}] SegmentedOption hover < {min_ratio}",
                        palette.name
                    );
                    assert!(
                        hsla_contrast_ratio(composite_hsla_over(opt.selected_fg, opt_sel), opt_sel)
                            >= min_ratio,
                        "[{} {surf_label} {bd_name}] SegmentedOption selected < {min_ratio}",
                        palette.name
                    );

                    let tab_hov = composite_hsla_over(tab.unselected_hover_bg, backdrop);
                    let tab_prs = composite_hsla_over(tab.unselected_pressed_bg, backdrop);
                    let tab_sel = composite_hsla_over(tab.selected_bg, backdrop);
                    assert!(
                        hsla_contrast_ratio(
                            composite_hsla_over(tab.unselected_hover_fg, tab_hov),
                            tab_hov
                        ) >= min_ratio,
                        "[{} {surf_label} {bd_name}] TabPill hover < {min_ratio}",
                        palette.name
                    );
                    assert!(
                        hsla_contrast_ratio(
                            composite_hsla_over(tab.unselected_hover_fg, tab_prs),
                            tab_prs
                        ) >= min_ratio,
                        "[{} {surf_label} {bd_name}] TabPill pressed < {min_ratio}",
                        palette.name
                    );
                    assert!(
                        hsla_contrast_ratio(composite_hsla_over(tab.selected_fg, tab_sel), tab_sel)
                            >= min_ratio,
                        "[{} {surf_label} {bd_name}] TabPill selected < {min_ratio}",
                        palette.name
                    );

                    let nav_hov = composite_hsla_over(nav.unselected_hover_bg, backdrop);
                    let nav_sel = composite_hsla_over(nav.selected_bg, backdrop);
                    let nav_sel_hov = composite_hsla_over(nav.selected_hover_bg, backdrop);
                    assert!(
                        hsla_contrast_ratio(
                            composite_hsla_over(nav.unselected_hover_fg, nav_hov),
                            nav_hov
                        ) >= min_ratio,
                        "[{} {surf_label} {bd_name}] NavRailItem hover < {min_ratio}",
                        palette.name
                    );
                    assert!(
                        hsla_contrast_ratio(composite_hsla_over(nav.selected_fg, nav_sel), nav_sel)
                            >= min_ratio,
                        "[{} {surf_label} {bd_name}] NavRailItem selected < {min_ratio}",
                        palette.name
                    );
                    assert!(
                        hsla_contrast_ratio(
                            composite_hsla_over(nav.selected_fg, nav_sel_hov),
                            nav_sel_hov
                        ) >= min_ratio,
                        "[{} {surf_label} {bd_name}] NavRailItem selected hover < {min_ratio}",
                        palette.name
                    );

                    if palette.high_contrast {
                        assert!(
                            hsla_contrast_ratio(
                                composite_hsla_over(opt.unselected_fg, backdrop),
                                backdrop
                            ) >= 7.0,
                            "[{} {surf_label} {bd_name}] HC SegmentedOption unselected < 7.0",
                            palette.name
                        );
                        assert!(
                            hsla_contrast_ratio(
                                composite_hsla_over(tab.unselected_fg, backdrop),
                                backdrop
                            ) >= 7.0,
                            "[{} {surf_label} {bd_name}] HC TabPill unselected < 7.0",
                            palette.name
                        );
                        assert!(
                            hsla_contrast_ratio(
                                composite_hsla_over(nav.unselected_fg, backdrop),
                                backdrop
                            ) >= 7.0,
                            "[{} {surf_label} {bd_name}] HC NavRailItem unselected < 7.0",
                            palette.name
                        );
                    }
                }
            }
        }
    }
}
