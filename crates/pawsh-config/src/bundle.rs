//! Settings Bundle Export (`.zip`), Validated Import with Preview Diff, and Reset All Settings
//! with Automatic Timestamped Backup (`P6.4`).
//!
//! Security & integrity invariants:
//! - **Strict Allowlist Export**: ONLY exports `manifest.json`, `config.toml`, `themes/*.toml`,
//!   standalone `keybindings.toml`, `profiles.toml` / `profiles/*.toml`, and `launch_configs.toml`.
//!   Strictly excludes keychain entries, `workspace_trust.json`, `history.redb`, `workspace.json`,
//!   auth tokens, vault keys, SSH private keys, and plugin runtime state.
//! - **Secret Scrubbing via P1.5 [`pawsh_core::SecretRedactor`]**: scrubs sensitive environment
//!   variables and secrets in `launch_configs.toml` startup commands AND plugin settings strings
//!   inside `config.toml` before writing the archive.
//! - **Strict Import Caps & Validation**: rejects oversized archives, excessive entry counts,
//!   zip-slip (`../`, absolute paths, backslashes, symlinks), zip bombs (enforced via streamed
//!   `Read::take` on every entry and cumulative uncompressed cap), disallowed filenames,
//!   SHA-256 manifest mismatches, and invalid TOML **before** mutating a single byte on disk.
//! - **Atomic Pre-Import & Pre-Reset Backups**: creates timestamped backups under
//!   `<config_root>/backups/` via [`pawsh_core::fs::atomic_write`] prior to applying an import or
//!   resetting settings to clean defaults.

use crate::app_config::AppConfig;
use crate::launch_configs::{LAUNCH_CONFIGS_FILENAME, LaunchConfigsFile, sha256_hex};
use crate::migrations::{CURRENT_CONFIG_VERSION, MigrationOutcome};
use crate::schema::ensure_schema_directive;
use crate::store::{ConfigStore, parse_config_str_detailed};
use crate::unknown_keys::{ConfigLoadReport, UnknownKeysReport};
use pawsh_core::{REDACTED_PLACEHOLDER, SecretRedactor};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Current format version for exported Pawsh settings bundles (`manifest.json`).
pub const SETTINGS_BUNDLE_FORMAT_VERSION: u32 = 1;

/// Filename of the integrity manifest embedded inside every exported `.zip` bundle.
pub const BUNDLE_MANIFEST_FILENAME: &str = "manifest.json";

/// Maximum compressed `.zip` archive size permitted on import (`16 MiB`).
pub const MAX_BUNDLE_ZIP_BYTES: u64 = 16 * 1024 * 1024;

/// Maximum number of entries permitted inside an imported `.zip` archive.
pub const MAX_BUNDLE_ENTRIES: usize = 256;

/// Maximum uncompressed byte size permitted for any single bundle entry (`4 MiB`).
pub const MAX_BUNDLE_SINGLE_ENTRY_BYTES: u64 = 4 * 1024 * 1024;

/// Maximum cumulative uncompressed bytes permitted across the entire bundle (`32 MiB`).
pub const MAX_BUNDLE_TOTAL_UNCOMPRESSED_BYTES: u64 = 32 * 1024 * 1024;

/// Subdirectory under `<config_root>` storing timestamped pre-import and pre-reset backups.
pub const SETTINGS_BACKUPS_DIRNAME: &str = "backups";

/// Filename prefix for automatic pre-import settings backup archives.
pub const PRE_IMPORT_BACKUP_PREFIX: &str = "settings-pre-import-";

/// Filename prefix for automatic pre-reset `config.toml` backups.
pub const PRE_RESET_BACKUP_PREFIX: &str = "config.toml.pre-reset-";

/// Classification of an allowlisted settings bundle payload entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BundleEntryKind {
    Config,
    Theme,
    Keybindings,
    Profiles,
    LaunchConfigs,
}

/// Integrity metadata for a single payload file inside a settings bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleManifestEntry {
    pub path: String,
    pub kind: BundleEntryKind,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Top-level `manifest.json` written into every exported Pawsh settings `.zip` bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsBundleManifest {
    pub format_version: u32,
    pub pawsh_version: String,
    pub config_version: u32,
    pub exported_at_utc: String,
    #[serde(default)]
    pub redacted_secret_count: usize,
    pub entries: Vec<BundleManifestEntry>,
}

/// Errors returned while exporting, inspecting, importing, or resetting settings bundles.
#[derive(Debug, Error)]
pub enum BundleError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("invalid JSON in bundle manifest: {0}")]
    InvalidManifestJson(#[from] serde_json::Error),
    #[error("bundle archive is not a regular file: {0}")]
    NotRegularFile(PathBuf),
    #[error(
        "bundle archive exceeds maximum allowed size ({actual_bytes} > {MAX_BUNDLE_ZIP_BYTES} bytes)"
    )]
    ArchiveTooLarge { actual_bytes: u64 },
    #[error("bundle archive contains too many entries ({count} > {MAX_BUNDLE_ENTRIES})")]
    TooManyEntries { count: usize },
    #[error("unsafe archive entry path rejected: '{0}'")]
    UnsafeEntryPath(String),
    #[error("disallowed archive entry rejected (secrets/untrusted files are not permitted): '{0}'")]
    DisallowedEntry(String),
    #[error("duplicate archive entry detected: '{0}'")]
    DuplicateEntry(String),
    #[error("archive entry '{path}' exceeds uncompressed size cap (possible zip bomb)")]
    ZipBombDetected { path: String },
    #[error("bundle is missing required '{BUNDLE_MANIFEST_FILENAME}'")]
    MissingManifest,
    #[error(
        "unsupported bundle format version {version} (maximum supported: {SETTINGS_BUNDLE_FORMAT_VERSION})"
    )]
    UnsupportedFormatVersion { version: u32 },
    #[error("manifest entry '{0}' is missing from archive")]
    ManifestEntryMissing(String),
    #[error("archive contains undeclared entry not listed in manifest: '{0}'")]
    UndeclaredEntry(String),
    #[error("SHA-256 checksum mismatch for '{path}'")]
    ChecksumMismatch { path: String },
    #[error("entry '{path}' is not valid UTF-8: {reason}")]
    InvalidUtf8 { path: String, reason: String },
    #[error("entry '{path}' failed TOML/schema validation: {reason}")]
    InvalidToml { path: String, reason: String },
    #[error("failed to serialize TOML during export: {0}")]
    TomlSerialize(#[from] toml::ser::Error),
    #[error("configuration store error: {0}")]
    Config(#[from] crate::ConfigError),
}

/// Result returned by [`export_settings_bundle`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportBundleSummary {
    pub output_path: PathBuf,
    pub manifest: SettingsBundleManifest,
    pub total_bytes_written: usize,
    pub redacted_secret_count: usize,
}

/// File-level diff classification shown in the Import Preview Diff modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileChangeKind {
    Added,
    Modified,
    Unchanged,
}

/// Per-file preview summary computed by [`inspect_settings_bundle`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleFileDiff {
    pub path: String,
    pub kind: BundleEntryKind,
    pub change: FileChangeKind,
    pub before_bytes: Option<usize>,
    pub after_bytes: usize,
}

/// Key-level diff classification for `config.toml` settings changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffChangeKind {
    Added,
    Changed,
    Removed,
}

/// Fine-grained `config.toml` setting change shown in the Import Preview Diff modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigSectionDiff {
    pub section: String,
    pub key_path: String,
    pub change: DiffChangeKind,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// Non-fatal validation or compatibility warning surfaced in [`ImportBundlePreview`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BundleWarning {
    UnknownKeys(UnknownKeysReport),
    FutureConfigVersion {
        file_version: u32,
        supported_version: u32,
    },
    WillMigrateConfig {
        from_version: u32,
        to_version: u32,
    },
    ContainsRedactedPlaceholders {
        count: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ValidatedBundleEntry {
    path: String,
    kind: BundleEntryKind,
    bytes: Vec<u8>,
}

/// Complete, validated preview of a settings bundle ready for user review before applying.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportBundlePreview {
    pub source_path: PathBuf,
    pub manifest: SettingsBundleManifest,
    pub file_diffs: Vec<BundleFileDiff>,
    pub config_diffs: Vec<ConfigSectionDiff>,
    pub unknown_keys: UnknownKeysReport,
    pub future_config_version: Option<u32>,
    pub migration_versions: Option<(u32, u32)>,
    pub warnings: Vec<BundleWarning>,
    entries: Vec<ValidatedBundleEntry>,
}

impl ImportBundlePreview {
    /// Total count of files that will be added or modified (excluding unchanged files).
    #[must_use]
    pub fn changed_file_count(&self) -> usize {
        self.file_diffs
            .iter()
            .filter(|f| f.change != FileChangeKind::Unchanged)
            .count()
    }

    /// Returns `(added, changed, removed)` counts across `config.toml` key-level diffs.
    #[must_use]
    pub fn config_diff_counts(&self) -> (usize, usize, usize) {
        let mut added = 0usize;
        let mut changed = 0usize;
        let mut removed = 0usize;
        for d in &self.config_diffs {
            match d.change {
                DiffChangeKind::Added => added += 1,
                DiffChangeKind::Changed => changed += 1,
                DiffChangeKind::Removed => removed += 1,
            }
        }
        (added, changed, removed)
    }

    /// Returns `true` when the bundle includes a `config.toml` entry.
    #[must_use]
    pub fn includes_config(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.kind == BundleEntryKind::Config)
    }
}

/// Result returned by [`apply_settings_bundle_import`].
#[derive(Clone, Debug, PartialEq)]
pub struct ImportApplyResult {
    pub config: AppConfig,
    pub load_report: ConfigLoadReport,
    pub backup_path: PathBuf,
    pub applied_files: Vec<String>,
    pub themes_updated: bool,
    pub launch_configs_updated: bool,
}

/// Result returned by [`reset_all_settings_with_backup`].
#[derive(Clone, Debug, PartialEq)]
pub struct ResetSettingsResult {
    pub config: AppConfig,
    pub backup_path: Option<PathBuf>,
}

/// Builds a suggested default export filename (`pawsh-settings-<UTC>.zip`).
#[must_use]
pub fn suggested_export_filename(now: SystemTime) -> String {
    let ts = pawsh_core::time::format_utc_timestamp_compact(now);
    format!("pawsh-settings-{ts}.zip")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BundleExportMode {
    /// Strict user export: rejects malformed UTF-8 / TOML instead of exporting broken files.
    Strict,
    /// Pre-import backup: preserves raw bounded bytes (scrubbed with `SecretRedactor` if UTF-8)
    /// when existing files on disk are corrupt so importing a valid bundle over a broken config
    /// succeeds while still archiving the broken file.
    BackupBestEffort,
}

/// Exports Pawsh's non-secret settings into a verified `.zip` bundle written atomically to
/// `dest_zip`.
///
/// Strictly excludes keychain dumps, `workspace_trust.json`, `history.redb`, `workspace.json`,
/// auth tokens, vault keys, and credentials, and scrubs sensitive env vars & secrets via P1.5
/// [`SecretRedactor`].
pub fn export_settings_bundle(
    store: &ConfigStore,
    dest_zip: &Path,
) -> Result<ExportBundleSummary, BundleError> {
    let (zip_bytes, manifest, redacted_secret_count) =
        build_settings_bundle_bytes(store, BundleExportMode::Strict)?;
    pawsh_core::fs::atomic_write(dest_zip, &zip_bytes).map_err(|source| BundleError::Io {
        path: dest_zip.to_path_buf(),
        source,
    })?;

    tracing::info!(
        path = %dest_zip.display(),
        entries = manifest.entries.len(),
        bytes = zip_bytes.len(),
        redacted_secret_count,
        "exported Pawsh settings bundle"
    );

    Ok(ExportBundleSummary {
        output_path: dest_zip.to_path_buf(),
        manifest,
        total_bytes_written: zip_bytes.len(),
        redacted_secret_count,
    })
}

fn build_settings_bundle_bytes(
    store: &ConfigStore,
    mode: BundleExportMode,
) -> Result<(Vec<u8>, SettingsBundleManifest, usize), BundleError> {
    let redactor = SecretRedactor::builtin_only();
    let mut payloads: Vec<(String, BundleEntryKind, Vec<u8>)> = Vec::new();
    let mut redacted_secret_count = 0usize;

    // 1. config.toml (sanitized, schema-headered, plugin secrets scrubbed)
    let config_path = store.config_path();
    let (config_bytes, config_version) = if config_path.exists() {
        let raw_bytes = read_bounded_file(&config_path, "config.toml")?;
        match std::str::from_utf8(&raw_bytes) {
            Ok(raw) => match toml::from_str::<toml::Table>(raw) {
                Ok(mut table) => {
                    redacted_secret_count += scrub_config_table_secrets(&mut table, &redactor);
                    let version = table
                        .get("config_version")
                        .and_then(toml::Value::as_integer)
                        .and_then(|v| u32::try_from(v).ok())
                        .unwrap_or(CURRENT_CONFIG_VERSION);
                    let pretty = toml::to_string_pretty(&table)?;
                    let with_schema = ensure_schema_directive(&pretty, None);
                    (with_schema.into_bytes(), version)
                }
                Err(err) => match mode {
                    BundleExportMode::Strict => {
                        return Err(BundleError::InvalidToml {
                            path: "config.toml".to_string(),
                            reason: err.to_string(),
                        });
                    }
                    BundleExportMode::BackupBestEffort => (
                        scrub_raw_fallback_bytes(raw_bytes, &redactor, &mut redacted_secret_count),
                        CURRENT_CONFIG_VERSION,
                    ),
                },
            },
            Err(err) => match mode {
                BundleExportMode::Strict => {
                    return Err(BundleError::InvalidUtf8 {
                        path: "config.toml".to_string(),
                        reason: err.to_string(),
                    });
                }
                BundleExportMode::BackupBestEffort => (raw_bytes, CURRENT_CONFIG_VERSION),
            },
        }
    } else {
        let defaults = AppConfig::default();
        let pretty = toml::to_string_pretty(&defaults)?;
        let with_schema = ensure_schema_directive(&pretty, None);
        (with_schema.into_bytes(), defaults.config_version)
    };
    payloads.push((
        "config.toml".to_string(),
        BundleEntryKind::Config,
        config_bytes,
    ));

    // 2. Custom themes (`themes/*.toml`)
    collect_allowlisted_toml_dir(
        &store.themes_dir(),
        "themes",
        BundleEntryKind::Theme,
        &redactor,
        mode,
        &mut redacted_secret_count,
        &mut payloads,
    )?;

    // 3. Optional standalone `keybindings.toml` (in addition to `[keybindings]` inside config.toml)
    collect_optional_toml_file(
        &store.root_dir().join("keybindings.toml"),
        "keybindings.toml",
        BundleEntryKind::Keybindings,
        &redactor,
        mode,
        &mut redacted_secret_count,
        &mut payloads,
    )?;

    // 4. Optional local profiles (`profiles.toml` and `profiles/*.toml`)
    collect_optional_toml_file(
        &store.root_dir().join("profiles.toml"),
        "profiles.toml",
        BundleEntryKind::Profiles,
        &redactor,
        mode,
        &mut redacted_secret_count,
        &mut payloads,
    )?;
    collect_allowlisted_toml_dir(
        &store.root_dir().join("profiles"),
        "profiles",
        BundleEntryKind::Profiles,
        &redactor,
        mode,
        &mut redacted_secret_count,
        &mut payloads,
    )?;

    // 5. Optional `launch_configs.toml` with sensitive env vars & startup commands scrubbed via SecretRedactor
    let launch_path = store.launch_configs_path();
    if is_regular_non_symlink(&launch_path) {
        let raw_bytes = read_bounded_file(&launch_path, LAUNCH_CONFIGS_FILENAME)?;
        let launch_bytes = match std::str::from_utf8(&raw_bytes) {
            Ok(raw) => match toml::from_str::<LaunchConfigsFile>(raw) {
                Ok(mut parsed) => {
                    redacted_secret_count += scrub_launch_configs_secrets(&mut parsed, &redactor);
                    toml::to_string_pretty(&parsed)?.into_bytes()
                }
                Err(err) => match mode {
                    BundleExportMode::Strict => {
                        return Err(BundleError::InvalidToml {
                            path: LAUNCH_CONFIGS_FILENAME.to_string(),
                            reason: err.to_string(),
                        });
                    }
                    BundleExportMode::BackupBestEffort => {
                        scrub_raw_fallback_bytes(raw_bytes, &redactor, &mut redacted_secret_count)
                    }
                },
            },
            Err(err) => match mode {
                BundleExportMode::Strict => {
                    return Err(BundleError::InvalidUtf8 {
                        path: LAUNCH_CONFIGS_FILENAME.to_string(),
                        reason: err.to_string(),
                    });
                }
                BundleExportMode::BackupBestEffort => raw_bytes,
            },
        };
        payloads.push((
            LAUNCH_CONFIGS_FILENAME.to_string(),
            BundleEntryKind::LaunchConfigs,
            launch_bytes,
        ));
    }

    // Build deterministic manifest entries
    payloads.sort_by(|a, b| a.0.cmp(&b.0));
    let manifest_entries: Vec<BundleManifestEntry> = payloads
        .iter()
        .map(|(path, kind, bytes)| BundleManifestEntry {
            path: path.clone(),
            kind: *kind,
            size_bytes: bytes.len() as u64,
            sha256: sha256_hex(bytes),
        })
        .collect();

    let manifest = SettingsBundleManifest {
        format_version: SETTINGS_BUNDLE_FORMAT_VERSION,
        pawsh_version: env!("CARGO_PKG_VERSION").to_string(),
        config_version,
        exported_at_utc: pawsh_core::format_utc_timestamp_iso(SystemTime::now()),
        redacted_secret_count,
        entries: manifest_entries,
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;

    // Write ZIP archive cleanly into memory
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        writer.start_file(BUNDLE_MANIFEST_FILENAME, opts)?;
        writer
            .write_all(&manifest_bytes)
            .map_err(|source| BundleError::Io {
                path: PathBuf::from(BUNDLE_MANIFEST_FILENAME),
                source,
            })?;

        for (archive_path, _, bytes) in &payloads {
            writer.start_file(archive_path.as_str(), opts)?;
            writer.write_all(bytes).map_err(|source| BundleError::Io {
                path: PathBuf::from(archive_path),
                source,
            })?;
        }

        writer.finish()?;
    }

    Ok((cursor.into_inner(), manifest, redacted_secret_count))
}

fn is_regular_non_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file())
}

fn read_bounded_file(disk_path: &Path, archive_path: &str) -> Result<Vec<u8>, BundleError> {
    let meta = fs::metadata(disk_path).map_err(|source| BundleError::Io {
        path: disk_path.to_path_buf(),
        source,
    })?;
    if meta.len() > MAX_BUNDLE_SINGLE_ENTRY_BYTES {
        return Err(BundleError::ZipBombDetected {
            path: archive_path.to_string(),
        });
    }
    let file = fs::File::open(disk_path).map_err(|source| BundleError::Io {
        path: disk_path.to_path_buf(),
        source,
    })?;
    let mut bytes = Vec::new();
    file.take(MAX_BUNDLE_SINGLE_ENTRY_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|source| BundleError::Io {
            path: disk_path.to_path_buf(),
            source,
        })?;
    if (bytes.len() as u64) > MAX_BUNDLE_SINGLE_ENTRY_BYTES {
        return Err(BundleError::ZipBombDetected {
            path: archive_path.to_string(),
        });
    }
    Ok(bytes)
}

fn scrub_raw_fallback_bytes(
    raw_bytes: Vec<u8>,
    redactor: &SecretRedactor,
    redacted_secret_count: &mut usize,
) -> Vec<u8> {
    if let Ok(text) = std::str::from_utf8(&raw_bytes) {
        let res = redactor.redact_detailed(text);
        if res.has_redactions() {
            *redacted_secret_count += res.redacted_count;
            return res.text.into_bytes();
        }
    }
    raw_bytes
}

fn collect_optional_toml_file(
    disk_path: &Path,
    archive_path: &str,
    kind: BundleEntryKind,
    redactor: &SecretRedactor,
    mode: BundleExportMode,
    redacted_secret_count: &mut usize,
    out: &mut Vec<(String, BundleEntryKind, Vec<u8>)>,
) -> Result<(), BundleError> {
    if !is_regular_non_symlink(disk_path) {
        return Ok(());
    }
    let raw_bytes = read_bounded_file(disk_path, archive_path)?;
    let scrub_sensitive_keys = kind == BundleEntryKind::Profiles;
    let final_bytes = match std::str::from_utf8(&raw_bytes) {
        Ok(raw) => match toml::from_str::<toml::Table>(raw) {
            Ok(mut table) => {
                let count = scrub_toml_table(&mut table, redactor, scrub_sensitive_keys);
                if count > 0 {
                    *redacted_secret_count += count;
                    toml::to_string_pretty(&table)?.into_bytes()
                } else {
                    raw_bytes
                }
            }
            Err(err) => match mode {
                BundleExportMode::Strict => {
                    return Err(BundleError::InvalidToml {
                        path: archive_path.to_string(),
                        reason: err.to_string(),
                    });
                }
                BundleExportMode::BackupBestEffort => {
                    scrub_raw_fallback_bytes(raw_bytes, redactor, redacted_secret_count)
                }
            },
        },
        Err(err) => match mode {
            BundleExportMode::Strict => {
                return Err(BundleError::InvalidUtf8 {
                    path: archive_path.to_string(),
                    reason: err.to_string(),
                });
            }
            BundleExportMode::BackupBestEffort => raw_bytes,
        },
    };
    out.push((archive_path.to_string(), kind, final_bytes));
    Ok(())
}

fn collect_allowlisted_toml_dir(
    dir_path: &Path,
    archive_subdir: &str,
    kind: BundleEntryKind,
    redactor: &SecretRedactor,
    mode: BundleExportMode,
    redacted_secret_count: &mut usize,
    out: &mut Vec<(String, BundleEntryKind, Vec<u8>)>,
) -> Result<(), BundleError> {
    let entries = match fs::read_dir(dir_path) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(BundleError::Io {
                path: dir_path.to_path_buf(),
                source,
            });
        }
    };

    let mut files = Vec::new();
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !is_safe_toml_filename(&name) {
            continue;
        }
        let path = entry.path();
        if !is_regular_non_symlink(&path) {
            continue;
        }
        files.push((name, path));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    for (name, path) in files {
        let archive_path = format!("{archive_subdir}/{name}");
        collect_optional_toml_file(
            &path,
            &archive_path,
            kind,
            redactor,
            mode,
            redacted_secret_count,
            out,
        )?;
    }
    Ok(())
}

fn is_safe_toml_filename(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.chars().any(char::is_control)
        && Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
}

fn classify_allowed_archive_path(raw_name: &str) -> Result<Option<BundleEntryKind>, BundleError> {
    if raw_name.is_empty()
        || raw_name.contains('\0')
        || raw_name.contains('\\')
        || raw_name.starts_with('/')
        || raw_name.chars().any(char::is_control)
    {
        return Err(BundleError::UnsafeEntryPath(raw_name.to_string()));
    }

    let path = Path::new(raw_name);
    for comp in path.components() {
        match comp {
            Component::Normal(_) => {}
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => {
                return Err(BundleError::UnsafeEntryPath(raw_name.to_string()));
            }
        }
    }

    if raw_name == BUNDLE_MANIFEST_FILENAME {
        return Ok(None);
    }
    if raw_name == "config.toml" {
        return Ok(Some(BundleEntryKind::Config));
    }
    if raw_name == "keybindings.toml" {
        return Ok(Some(BundleEntryKind::Keybindings));
    }
    if raw_name == "profiles.toml" {
        return Ok(Some(BundleEntryKind::Profiles));
    }
    if raw_name == LAUNCH_CONFIGS_FILENAME {
        return Ok(Some(BundleEntryKind::LaunchConfigs));
    }
    if let Some(rest) = raw_name.strip_prefix("themes/")
        && is_safe_toml_filename(rest)
    {
        return Ok(Some(BundleEntryKind::Theme));
    }
    if let Some(rest) = raw_name.strip_prefix("profiles/")
        && is_safe_toml_filename(rest)
    {
        return Ok(Some(BundleEntryKind::Profiles));
    }

    Err(BundleError::DisallowedEntry(raw_name.to_string()))
}

/// Inspects and strictly validates a `.zip` settings bundle **without mutating disk**, computing
/// a complete per-file and per-config-key [`ImportBundlePreview`] for user confirmation.
pub fn inspect_settings_bundle(
    store: &ConfigStore,
    zip_path: &Path,
) -> Result<ImportBundlePreview, BundleError> {
    let meta = fs::metadata(zip_path).map_err(|source| BundleError::Io {
        path: zip_path.to_path_buf(),
        source,
    })?;
    if !meta.is_file() {
        return Err(BundleError::NotRegularFile(zip_path.to_path_buf()));
    }
    if meta.len() > MAX_BUNDLE_ZIP_BYTES {
        return Err(BundleError::ArchiveTooLarge {
            actual_bytes: meta.len(),
        });
    }

    let file = fs::File::open(zip_path).map_err(|source| BundleError::Io {
        path: zip_path.to_path_buf(),
        source,
    })?;
    let mut archive = ZipArchive::new(file)?;
    if archive.len() > MAX_BUNDLE_ENTRIES {
        return Err(BundleError::TooManyEntries {
            count: archive.len(),
        });
    }

    let mut manifest_bytes: Option<Vec<u8>> = None;
    let mut payload_map: BTreeMap<String, (BundleEntryKind, Vec<u8>)> = BTreeMap::new();
    let mut total_uncompressed: u64 = 0;

    for idx in 0..archive.len() {
        let entry = archive.by_index(idx)?;
        let raw_name = entry.name()?.into_owned();

        // Reject symlink entries explicitly (Unix S_IFLNK = 0o120000).
        if let Some(mode) = entry.unix_mode()
            && (mode & 0o170000) == 0o120000
        {
            return Err(BundleError::UnsafeEntryPath(raw_name));
        }

        // Ignore explicit directory markers only for allowlisted subdirs (`themes/`, `profiles/`).
        if entry.is_dir() {
            if raw_name == "themes/" || raw_name == "profiles/" {
                continue;
            }
            return Err(BundleError::DisallowedEntry(raw_name));
        }

        let kind_opt = classify_allowed_archive_path(&raw_name)?;

        // Anti-zip-bomb check: verify declared size AND enforce streamed `Read::take` cap!
        if entry.size() > MAX_BUNDLE_SINGLE_ENTRY_BYTES {
            return Err(BundleError::ZipBombDetected { path: raw_name });
        }

        let remaining_total =
            MAX_BUNDLE_TOTAL_UNCOMPRESSED_BYTES.saturating_sub(total_uncompressed);
        let read_limit = MAX_BUNDLE_SINGLE_ENTRY_BYTES.min(remaining_total);
        let mut buf = Vec::with_capacity(entry.size().min(read_limit).min(64 * 1024) as usize);
        entry
            .take(read_limit.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|source| BundleError::Io {
                path: zip_path.to_path_buf(),
                source,
            })?;
        if buf.len() as u64 > read_limit {
            return Err(BundleError::ZipBombDetected { path: raw_name });
        }
        total_uncompressed = total_uncompressed.saturating_add(buf.len() as u64);

        match kind_opt {
            None => {
                if manifest_bytes.is_some() {
                    return Err(BundleError::DuplicateEntry(raw_name));
                }
                manifest_bytes = Some(buf);
            }
            Some(kind) => {
                if payload_map.contains_key(&raw_name) {
                    return Err(BundleError::DuplicateEntry(raw_name));
                }
                payload_map.insert(raw_name, (kind, buf));
            }
        }
    }

    let manifest_raw = manifest_bytes.ok_or(BundleError::MissingManifest)?;
    let manifest: SettingsBundleManifest = serde_json::from_slice(&manifest_raw)?;
    if manifest.format_version == 0 || manifest.format_version > SETTINGS_BUNDLE_FORMAT_VERSION {
        return Err(BundleError::UnsupportedFormatVersion {
            version: manifest.format_version,
        });
    }

    // Verify manifest entries match archive payloads 1-to-1 with exact SHA-256 digests.
    let mut declared_paths = BTreeSet::new();
    for entry in &manifest.entries {
        let Some(expected_kind) = classify_allowed_archive_path(&entry.path)? else {
            return Err(BundleError::DisallowedEntry(entry.path.clone()));
        };
        if !declared_paths.insert(entry.path.clone()) {
            return Err(BundleError::DuplicateEntry(entry.path.clone()));
        }
        let Some((actual_kind, bytes)) = payload_map.get(&entry.path) else {
            return Err(BundleError::ManifestEntryMissing(entry.path.clone()));
        };
        if *actual_kind != expected_kind {
            return Err(BundleError::DisallowedEntry(entry.path.clone()));
        }
        if bytes.len() as u64 != entry.size_bytes
            || !sha256_hex(bytes).eq_ignore_ascii_case(&entry.sha256)
        {
            return Err(BundleError::ChecksumMismatch {
                path: entry.path.clone(),
            });
        }
    }
    for path in payload_map.keys() {
        if !declared_paths.contains(path) {
            return Err(BundleError::UndeclaredEntry(path.clone()));
        }
    }

    // Strictly validate every TOML payload BEFORE computing diffs or allowing apply.
    let mut unknown_keys = UnknownKeysReport::default();
    let mut future_config_version = None;
    let mut migration_versions = None;
    let mut incoming_config_table: Option<toml::Table> = None;
    let mut validated_entries = Vec::with_capacity(payload_map.len());
    let mut redacted_placeholder_count = 0usize;

    for (path, (kind, bytes)) in payload_map {
        let text = std::str::from_utf8(&bytes).map_err(|err| BundleError::InvalidUtf8 {
            path: path.clone(),
            reason: err.to_string(),
        })?;
        redacted_placeholder_count += text.matches("[REDACTED").count();

        match kind {
            BundleEntryKind::Config => {
                let (cfg, report, migration) =
                    parse_config_str_detailed(text).map_err(|err| BundleError::InvalidToml {
                        path: path.clone(),
                        reason: err.to_string(),
                    })?;
                unknown_keys = report.unknown_keys;
                future_config_version = report.future_config_version;
                if let MigrationOutcome::Migrated {
                    from_version,
                    to_version,
                    ..
                } = migration
                {
                    migration_versions = Some((from_version, to_version));
                }
                let normalized_toml =
                    toml::to_string_pretty(&cfg).map_err(|err| BundleError::InvalidToml {
                        path: path.clone(),
                        reason: err.to_string(),
                    })?;
                let parsed_tbl: toml::Table =
                    toml::from_str(&normalized_toml).map_err(|err| BundleError::InvalidToml {
                        path: path.clone(),
                        reason: err.to_string(),
                    })?;
                incoming_config_table = Some(parsed_tbl);
            }
            BundleEntryKind::LaunchConfigs => {
                let _: LaunchConfigsFile =
                    toml::from_str(text).map_err(|err| BundleError::InvalidToml {
                        path: path.clone(),
                        reason: err.to_string(),
                    })?;
            }
            BundleEntryKind::Theme | BundleEntryKind::Keybindings | BundleEntryKind::Profiles => {
                let _: toml::Table =
                    toml::from_str(text).map_err(|err| BundleError::InvalidToml {
                        path: path.clone(),
                        reason: err.to_string(),
                    })?;
            }
        }

        validated_entries.push(ValidatedBundleEntry { path, kind, bytes });
    }

    // Compute per-file diffs against current store on disk.
    let mut file_diffs = Vec::with_capacity(validated_entries.len());
    for entry in &validated_entries {
        let target_path = resolve_target_path(store, &entry.path);
        let existing_bytes = fs::read(&target_path).ok();
        let (change, before_bytes) = match existing_bytes {
            None => (FileChangeKind::Added, None),
            Some(prev) if prev == entry.bytes => (FileChangeKind::Unchanged, Some(prev.len())),
            Some(prev) => (FileChangeKind::Modified, Some(prev.len())),
        };
        file_diffs.push(BundleFileDiff {
            path: entry.path.clone(),
            kind: entry.kind,
            change,
            before_bytes,
            after_bytes: entry.bytes.len(),
        });
    }

    // Compute fine-grained per-key diff for `config.toml`.
    let config_diffs = if let Some(ref next_tbl) = incoming_config_table {
        let current_tbl = load_current_config_table_for_diff(store);
        diff_toml_tables(&current_tbl, next_tbl)
    } else {
        Vec::new()
    };

    let mut warnings = Vec::new();
    if !unknown_keys.is_empty() {
        warnings.push(BundleWarning::UnknownKeys(unknown_keys.clone()));
    }
    if let Some(file_version) = future_config_version {
        warnings.push(BundleWarning::FutureConfigVersion {
            file_version,
            supported_version: CURRENT_CONFIG_VERSION,
        });
    }
    if let Some((from_version, to_version)) = migration_versions {
        warnings.push(BundleWarning::WillMigrateConfig {
            from_version,
            to_version,
        });
    }
    if redacted_placeholder_count > 0 {
        warnings.push(BundleWarning::ContainsRedactedPlaceholders {
            count: redacted_placeholder_count,
        });
    }

    Ok(ImportBundlePreview {
        source_path: zip_path.to_path_buf(),
        manifest,
        file_diffs,
        config_diffs,
        unknown_keys,
        future_config_version,
        migration_versions,
        warnings,
        entries: validated_entries,
    })
}

/// Applies a validated [`ImportBundlePreview`] atomically after creating a timestamped backup
/// archive of the user's current settings under `<config_root>/backups/`.
pub fn apply_settings_bundle_import(
    store: &ConfigStore,
    preview: &ImportBundlePreview,
) -> Result<ImportApplyResult, BundleError> {
    // 1. Automatic timestamped backup of current settings BEFORE touching live files!
    // Uses best-effort mode so restoring a valid bundle over a corrupt config.toml /
    // launch_configs.toml succeeds while preserving the broken file inside the backup archive.
    let backup_dir = store.root_dir().join(SETTINGS_BACKUPS_DIRNAME);
    let ts = pawsh_core::time::format_utc_timestamp_compact(SystemTime::now());
    let backup_path = next_available_file(
        &backup_dir,
        &format!("{PRE_IMPORT_BACKUP_PREFIX}{ts}"),
        ".zip",
    );
    let (backup_bytes, _, _) =
        build_settings_bundle_bytes(store, BundleExportMode::BackupBestEffort)?;
    pawsh_core::fs::atomic_write(&backup_path, &backup_bytes).map_err(|source| {
        BundleError::Io {
            path: backup_path.clone(),
            source,
        }
    })?;

    // 2. Apply every validated payload atomically.
    let mut applied_files = Vec::with_capacity(preview.entries.len());
    let mut themes_updated = false;
    let mut launch_configs_updated = false;

    for entry in &preview.entries {
        match entry.kind {
            BundleEntryKind::Config => {
                let text =
                    std::str::from_utf8(&entry.bytes).map_err(|err| BundleError::InvalidUtf8 {
                        path: entry.path.clone(),
                        reason: err.to_string(),
                    })?;
                let (cfg, report, migration) =
                    parse_config_str_detailed(text).map_err(|err| BundleError::InvalidToml {
                        path: entry.path.clone(),
                        reason: err.to_string(),
                    })?;
                let bytes_to_write = if migration.was_migrated() {
                    let pretty = toml::to_string_pretty(&cfg)?;
                    ensure_schema_directive(&pretty, None).into_bytes()
                } else {
                    ensure_schema_directive(text, None).into_bytes()
                };
                store.clear_recovery_state();
                store.record_internal_config_bytes(&bytes_to_write);
                pawsh_core::fs::atomic_write(&store.config_path(), &bytes_to_write).map_err(
                    |source| BundleError::Io {
                        path: store.config_path(),
                        source,
                    },
                )?;
                store.set_last_load_report(report);
            }
            BundleEntryKind::Theme => {
                let file_name = entry.path.strip_prefix("themes/").unwrap_or(&entry.path);
                let _ = store.save_theme_file(file_name, &entry.bytes)?;
                themes_updated = true;
            }
            BundleEntryKind::LaunchConfigs => {
                let target = resolve_target_path(store, &entry.path);
                pawsh_core::fs::atomic_write(&target, &entry.bytes).map_err(|source| {
                    BundleError::Io {
                        path: target,
                        source,
                    }
                })?;
                launch_configs_updated = true;
            }
            BundleEntryKind::Keybindings | BundleEntryKind::Profiles => {
                let target = resolve_target_path(store, &entry.path);
                pawsh_core::fs::atomic_write(&target, &entry.bytes).map_err(|source| {
                    BundleError::Io {
                        path: target,
                        source,
                    }
                })?;
            }
        }
        applied_files.push(entry.path.clone());
    }

    let (config, load_report) = store.load_config_with_report()?;
    tracing::info!(
        backup = %backup_path.display(),
        applied_count = applied_files.len(),
        themes_updated,
        launch_configs_updated,
        "applied Pawsh settings bundle import"
    );

    Ok(ImportApplyResult {
        config,
        load_report,
        backup_path,
        applied_files,
        themes_updated,
        launch_configs_updated,
    })
}

/// Automatically creates a timestamped backup of the user's current `config.toml` under
/// `<config_root>/backups/config.toml.pre-reset-<UTC>` and atomically resets `config.toml` to
/// clean [`AppConfig::default()`] (`CURRENT_CONFIG_VERSION` + `#:schema` header).
pub fn reset_all_settings_with_backup(
    store: &ConfigStore,
) -> Result<ResetSettingsResult, BundleError> {
    let config_path = store.config_path();
    let backup_path = if config_path.exists() {
        let raw_bytes = fs::read(&config_path).map_err(|source| BundleError::Io {
            path: config_path.clone(),
            source,
        })?;
        let backup_dir = store.root_dir().join(SETTINGS_BACKUPS_DIRNAME);
        let ts = pawsh_core::time::format_utc_timestamp_compact(SystemTime::now());
        let target =
            next_available_file(&backup_dir, &format!("{PRE_RESET_BACKUP_PREFIX}{ts}"), "");
        pawsh_core::fs::atomic_write(&target, &raw_bytes).map_err(|source| BundleError::Io {
            path: target.clone(),
            source,
        })?;
        tracing::info!(
            backup = %target.display(),
            bytes = raw_bytes.len(),
            "saved automatic pre-reset config.toml backup"
        );
        Some(target)
    } else {
        None
    };

    let config = store.reset_to_defaults()?;
    Ok(ResetSettingsResult {
        config,
        backup_path,
    })
}

fn resolve_target_path(store: &ConfigStore, archive_path: &str) -> PathBuf {
    let mut target = store.root_dir().to_path_buf();
    for segment in archive_path.split('/') {
        target.push(segment);
    }
    target
}

fn next_available_file(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let candidate = dir.join(format!("{stem}{ext}"));
    if !candidate.exists() {
        return candidate;
    }
    for seq in 1u32..=9_999 {
        let next = dir.join(format!("{stem}-{seq:04}{ext}"));
        if !next.exists() {
            return next;
        }
    }
    let ms = pawsh_core::time::unix_epoch_ms();
    dir.join(format!("{stem}-{ms}{ext}"))
}

fn load_current_config_table_for_diff(store: &ConfigStore) -> toml::Table {
    let cfg = store.load_config_readonly().unwrap_or_default();
    toml::to_string_pretty(&cfg)
        .ok()
        .and_then(|s| toml::from_str::<toml::Table>(&s).ok())
        .unwrap_or_default()
}

fn diff_toml_tables(before: &toml::Table, after: &toml::Table) -> Vec<ConfigSectionDiff> {
    let mut out = Vec::new();
    diff_tables_recursive(before, after, "", &mut out);
    out.sort_by(|a, b| a.key_path.cmp(&b.key_path));
    out
}

fn diff_tables_recursive(
    before: &toml::Table,
    after: &toml::Table,
    prefix: &str,
    out: &mut Vec<ConfigSectionDiff>,
) {
    let mut all_keys = BTreeSet::new();
    all_keys.extend(before.keys().cloned());
    all_keys.extend(after.keys().cloned());

    for key in all_keys {
        let full_path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        let section = full_path.split('.').next().unwrap_or("general").to_string();

        match (before.get(&key), after.get(&key)) {
            (Some(toml::Value::Table(b_sub)), Some(toml::Value::Table(a_sub))) => {
                diff_tables_recursive(b_sub, a_sub, &full_path, out);
            }
            (Some(b_val), Some(a_val)) => {
                if b_val != a_val {
                    out.push(ConfigSectionDiff {
                        section,
                        key_path: full_path,
                        change: DiffChangeKind::Changed,
                        before: Some(format_diff_value(b_val)),
                        after: Some(format_diff_value(a_val)),
                    });
                }
            }
            (None, Some(a_val)) => {
                if let toml::Value::Table(a_sub) = a_val {
                    diff_tables_recursive(&toml::Table::new(), a_sub, &full_path, out);
                } else {
                    out.push(ConfigSectionDiff {
                        section,
                        key_path: full_path,
                        change: DiffChangeKind::Added,
                        before: None,
                        after: Some(format_diff_value(a_val)),
                    });
                }
            }
            (Some(b_val), None) => {
                if let toml::Value::Table(b_sub) = b_val {
                    diff_tables_recursive(b_sub, &toml::Table::new(), &full_path, out);
                } else {
                    out.push(ConfigSectionDiff {
                        section,
                        key_path: full_path,
                        change: DiffChangeKind::Removed,
                        before: Some(format_diff_value(b_val)),
                        after: None,
                    });
                }
            }
            (None, None) => {}
        }
    }
}

fn format_diff_value(val: &toml::Value) -> String {
    const MAX_LEN: usize = 72;
    let raw = match val {
        toml::Value::String(s) => format!("\"{s}\""),
        other => other.to_string(),
    };
    if raw.chars().count() <= MAX_LEN {
        raw
    } else {
        let prefix: String = raw.chars().take(MAX_LEN - 1).collect();
        format!("{prefix}…")
    }
}

/// Checks whether a key or env var name clearly denotes a secret/credential/token/key.
fn is_sensitive_key_name(key: &str) -> bool {
    let upper = key.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return false;
    }
    let tokens: Vec<&str> = upper
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();

    if tokens.iter().any(|&tok| {
        matches!(
            tok,
            "PASSWORD"
                | "PASSWD"
                | "PASSPHRASE"
                | "SECRET"
                | "SECRETS"
                | "TOKEN"
                | "TOKENS"
                | "APIKEY"
                | "CREDENTIAL"
                | "CREDENTIALS"
                | "COOKIE"
                | "PRIVATEKEY"
        )
    }) {
        // Avoid false-positive redaction on non-secret numeric/boolean config knobs handled
        // separately; for string values, check compound names like `API_KEY` or `PRIVATE_KEY`.
        return true;
    }

    // Compound sensitive patterns (e.g. `OPENAI_API_KEY`, `AWS_SECRET_ACCESS_KEY`, `VAULT_KEY`,
    // `AUTH_HEADER`, `DATABASE_URL`).
    let has_key_suffix = tokens.last().copied() == Some("KEY")
        && tokens.iter().any(|&tok| {
            matches!(
                tok,
                "API"
                    | "ACCESS"
                    | "SECRET"
                    | "PRIVATE"
                    | "VAULT"
                    | "MASTER"
                    | "ENCRYPTION"
                    | "SIGNING"
                    | "SSH"
                    | "GPG"
                    | "AUTH"
                    | "CLIENT"
                    | "SYNC"
                    | "SESSION"
            )
        });
    let has_auth_header = tokens.contains(&"AUTH")
        && (tokens.contains(&"HEADER") || tokens.contains(&"BEARER") || tokens.contains(&"BASIC"));

    has_key_suffix || has_auth_header
}

fn scrub_config_table_secrets(root: &mut toml::Table, redactor: &SecretRedactor) -> usize {
    let Some(plugins) = root.get_mut("plugins").and_then(toml::Value::as_table_mut) else {
        return 0;
    };
    let Some(settings) = plugins
        .get_mut("settings")
        .and_then(toml::Value::as_table_mut)
    else {
        return 0;
    };
    scrub_toml_table(settings, redactor, true)
}

fn scrub_toml_table(
    table: &mut toml::Table,
    redactor: &SecretRedactor,
    scrub_sensitive_keys: bool,
) -> usize {
    let mut count = 0usize;
    for (key, val) in table.iter_mut() {
        match val {
            toml::Value::String(s) => {
                if s.trim().is_empty() || s == REDACTED_PLACEHOLDER {
                    continue;
                }
                if scrub_sensitive_keys && is_sensitive_key_name(key) {
                    *s = REDACTED_PLACEHOLDER.to_string();
                    count += 1;
                    continue;
                }
                let res = redactor.redact_detailed(s);
                if res.has_redactions() {
                    *s = res.text;
                    count += res.redacted_count;
                    continue;
                }
                if scrub_sensitive_keys {
                    let assignment = format!("{key}={s}");
                    let assigned = redactor.redact_detailed(&assignment);
                    if assigned.has_redactions() {
                        *s = REDACTED_PLACEHOLDER.to_string();
                        count += assigned.redacted_count;
                    }
                }
            }
            toml::Value::Table(sub) => {
                count += scrub_toml_table(sub, redactor, scrub_sensitive_keys);
            }
            toml::Value::Array(items) => {
                for item in items {
                    count += scrub_toml_value_in_array(item, key, redactor, scrub_sensitive_keys);
                }
            }
            _ => {}
        }
    }
    count
}

fn scrub_toml_value_in_array(
    val: &mut toml::Value,
    parent_key: &str,
    redactor: &SecretRedactor,
    scrub_sensitive_keys: bool,
) -> usize {
    match val {
        toml::Value::String(s) => {
            if s.trim().is_empty() || s == REDACTED_PLACEHOLDER {
                return 0;
            }
            if scrub_sensitive_keys && is_sensitive_key_name(parent_key) {
                *s = REDACTED_PLACEHOLDER.to_string();
                1
            } else {
                let res = redactor.redact_detailed(s);
                if res.has_redactions() {
                    *s = res.text;
                    res.redacted_count
                } else {
                    0
                }
            }
        }
        toml::Value::Table(sub) => scrub_toml_table(sub, redactor, scrub_sensitive_keys),
        toml::Value::Array(items) => items
            .iter_mut()
            .map(|item| scrub_toml_value_in_array(item, parent_key, redactor, scrub_sensitive_keys))
            .sum(),
        _ => 0,
    }
}

fn scrub_launch_configs_secrets(file: &mut LaunchConfigsFile, redactor: &SecretRedactor) -> usize {
    let mut count = 0usize;
    for cfg in &mut file.configs {
        for tab in &mut cfg.tabs {
            count += scrub_launch_split_node(&mut tab.layout, redactor);
        }
    }
    count
}

fn scrub_launch_split_node(
    node: &mut crate::launch_configs::LaunchSplitNode,
    redactor: &SecretRedactor,
) -> usize {
    match node {
        crate::launch_configs::LaunchSplitNode::Pane(pane) => {
            let mut count = 0usize;
            for (k, v) in &mut pane.env {
                if v.trim().is_empty() || v == REDACTED_PLACEHOLDER {
                    continue;
                }
                if is_sensitive_key_name(k) {
                    *v = REDACTED_PLACEHOLDER.to_string();
                    count += 1;
                    continue;
                }
                let direct = redactor.redact_detailed(v);
                if direct.has_redactions() {
                    *v = direct.text;
                    count += direct.redacted_count;
                    continue;
                }
                let assignment = format!("{k}={v}");
                let assigned = redactor.redact_detailed(&assignment);
                if assigned.has_redactions() {
                    *v = REDACTED_PLACEHOLDER.to_string();
                    count += assigned.redacted_count;
                }
            }
            for cmd in &mut pane.startup_commands {
                let res = redactor.redact_detailed(cmd);
                if res.has_redactions() {
                    *cmd = res.text;
                    count += res.redacted_count;
                }
            }
            count
        }
        crate::launch_configs::LaunchSplitNode::Split { first, second, .. } => {
            scrub_launch_split_node(first, redactor) + scrub_launch_split_node(second, redactor)
        }
    }
}
