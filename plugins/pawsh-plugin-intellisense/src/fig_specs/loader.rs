//! Bounded, off-UI-thread directory scanner & loader for `<config>/completions/*.json`.
//!
//! Enforces strict safety caps:
//! - Max [`MAX_SPEC_FILES`] (1,000) `.json` files loaded per scan.
//! - Max [`MAX_SPEC_FILE_BYTES`] (1 MiB) per `.json` file (checked both via metadata AND bounded
//!   `Read::take` to avoid TOCTOU OOM).
//! - Rejects symlinks and hidden dotfiles (e.g. `.pack-meta.json`, `.DS_Store`).
//! - User specs in `<config>/completions/` take precedence over community specs in
//!   `<config>/completions/community/`.
//! - Invalid/malformed/oversized/too-deep JSON files are logged and collected into
//!   [`FigLoadReport::errors`] without affecting any valid spec.

use crate::config::COMMUNITY_PACK_SUBDIR;
use crate::fig_specs::pack_download::{InstalledCommunityPack, read_installed_pack_meta};
use crate::fig_specs::schema::{FigCommandSpec, FigSpecError, parse_fig_spec_bytes};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Hard upper bound on `.json` completion spec files loaded per directory scan.
pub const MAX_SPEC_FILES: usize = 1_000;
/// Hard upper bound on individual `.json` completion spec file size (1 MiB).
pub const MAX_SPEC_FILE_BYTES: u64 = 1024 * 1024;
/// Maximum subdirectory traversal depth inside `<config>/completions/`.
const MAX_SCAN_DIR_DEPTH: usize = 2;
/// Maximum number of per-file error entries retained in [`FigLoadReport::errors`] for UI display.
pub const MAX_REPORTED_ERRORS: usize = 50;

/// A structured non-fatal error captured while loading a single external `.json` spec file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigSpecLoadError {
    pub file_name: String,
    pub message: String,
}

/// Diagnostic & summary snapshot of the most recent `<config>/completions/` load.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FigLoadReport {
    pub loaded_count: usize,
    pub user_spec_count: usize,
    pub community_spec_count: usize,
    pub skipped_overflow_files: usize,
    pub ignored_script_generators: usize,
    pub errors: Vec<FigSpecLoadError>,
    pub total_error_count: usize,
    pub completions_dir: PathBuf,
    pub is_loading: bool,
    pub community_pack: Option<InstalledCommunityPack>,
}

/// Immutable loaded catalog of external Fig/withfig JSON specs ready for O(1) lookup.
#[derive(Clone, Debug, Default)]
pub struct LoadedFigCatalog {
    /// Ordered deduplicated list of all loaded specs (user specs first, then community specs).
    pub specs: Vec<Arc<FigCommandSpec>>,
    /// Exact name & alias lookup table (`name -> index into specs`).
    pub exact_index: HashMap<String, usize>,
    /// ASCII-lowercased name & alias lookup table (used on Windows / PowerShell / CMD).
    pub lower_index: HashMap<String, usize>,
    /// Diagnostics & counts from the directory scan.
    pub report: FigLoadReport,
}

impl LoadedFigCatalog {
    /// Constructs a catalog from an explicit list of specs (ideal for unit tests).
    #[must_use]
    pub fn from_specs(specs: Vec<FigCommandSpec>, completions_dir: PathBuf) -> Self {
        let mut catalog = Self {
            specs: Vec::new(),
            exact_index: HashMap::new(),
            lower_index: HashMap::new(),
            report: FigLoadReport {
                completions_dir,
                ..FigLoadReport::default()
            },
        };
        for spec in specs {
            catalog.insert_spec(spec);
        }
        catalog.report.loaded_count = catalog.specs.len();
        catalog
    }

    fn insert_spec(&mut self, spec: FigCommandSpec) {
        let primary_lower = spec.name.to_ascii_lowercase();
        // User specs are scanned before community specs; never let a later/lower-priority file
        // overwrite an already-registered command name.
        if self.exact_index.contains_key(&spec.name)
            || self.lower_index.contains_key(&primary_lower)
        {
            return;
        }
        let is_community = spec.is_community;
        let idx = self.specs.len();
        let primary = spec.name.clone();
        let aliases = spec.aliases.clone();
        self.specs.push(Arc::new(spec));

        self.exact_index.insert(primary, idx);
        self.lower_index.entry(primary_lower).or_insert(idx);

        for alias in aliases {
            self.exact_index.entry(alias.clone()).or_insert(idx);
            self.lower_index
                .entry(alias.to_ascii_lowercase())
                .or_insert(idx);
        }

        if is_community {
            self.report.community_spec_count += 1;
        } else {
            self.report.user_spec_count += 1;
        }
    }

    /// Looks up a Fig command spec by command name or alias.
    #[must_use]
    pub fn lookup(&self, normalized_cmd: &str, case_insensitive: bool) -> Option<&FigCommandSpec> {
        let idx = if case_insensitive {
            self.lower_index
                .get(&normalized_cmd.to_ascii_lowercase())
                .copied()
        } else {
            self.exact_index.get(normalized_cmd).copied()
        }?;
        self.specs.get(idx).map(Arc::as_ref)
    }

    /// Returns all loaded Fig specs.
    #[inline]
    #[must_use]
    pub fn all_specs(&self) -> &[Arc<FigCommandSpec>] {
        &self.specs
    }
}

/// Synchronously scans `completions_dir` and parses all valid Fig `.json` specs within safety caps.
///
/// MUST only be called on a background worker thread (or in unit tests), NEVER on the UI thread!
#[must_use]
pub fn load_fig_specs_from_dir(completions_dir: &Path) -> LoadedFigCatalog {
    let mut catalog = LoadedFigCatalog {
        specs: Vec::new(),
        exact_index: HashMap::new(),
        lower_index: HashMap::new(),
        report: FigLoadReport {
            completions_dir: completions_dir.to_path_buf(),
            community_pack: read_installed_pack_meta(completions_dir),
            ..FigLoadReport::default()
        },
    };

    if !completions_dir.exists() {
        return catalog;
    }

    let mut discovered: Vec<(PathBuf, String, bool)> = Vec::new();
    collect_json_files_bounded(
        completions_dir,
        completions_dir,
        0,
        false,
        &mut discovered,
        &mut catalog.report.skipped_overflow_files,
    );

    // Deterministic priority ordering: user specs (is_community = false) FIRST, then community
    // specs (is_community = true), sorted lexicographically within each tier.
    discovered.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| a.1.cmp(&b.1)));

    for (path, rel_label, is_community) in discovered {
        match read_and_parse_spec_file(&path, &rel_label, is_community) {
            Ok(parsed) => {
                catalog.report.ignored_script_generators = catalog
                    .report
                    .ignored_script_generators
                    .saturating_add(parsed.ignored_script_generators);
                catalog.insert_spec(parsed.spec);
            }
            Err(err) => {
                tracing::warn!(
                    file = %rel_label,
                    error = %err,
                    "failed to load external Fig completion spec"
                );
                catalog.report.total_error_count += 1;
                if catalog.report.errors.len() < MAX_REPORTED_ERRORS {
                    catalog.report.errors.push(FigSpecLoadError {
                        file_name: rel_label,
                        message: err.to_string(),
                    });
                }
            }
        }
    }

    catalog.report.loaded_count = catalog.specs.len();
    catalog
}

fn collect_json_files_bounded(
    root: &Path,
    dir: &Path,
    depth: usize,
    in_community: bool,
    out: &mut Vec<(PathBuf, String, bool)>,
    skipped_overflow: &mut usize,
) {
    if depth > MAX_SCAN_DIR_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };

    // Sort entries per directory so user files vs community subdir order is deterministic.
    let mut subdirs: Vec<(PathBuf, bool)> = Vec::new();
    let mut files: Vec<(PathBuf, String)> = Vec::new();

    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        // Security: never follow symlinks while scanning completion directories.
        if ft.is_symlink() {
            continue;
        }
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy();
        // Skip hidden dotfiles/directories (`.pack-meta.json`, `.community-staging-*`, `.DS_Store`).
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            let child_is_community = in_community || (depth == 0 && name == COMMUNITY_PACK_SUBDIR);
            subdirs.push((path, child_is_community));
        } else if ft.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            let rel = path.strip_prefix(root).map_or_else(
                |_| name.into_owned(),
                |p| p.to_string_lossy().replace('\\', "/"),
            );
            files.push((path, rel));
        }
    }

    files.sort_by(|a, b| a.1.cmp(&b.1));
    for (path, rel) in files {
        if out.len() >= MAX_SPEC_FILES {
            *skipped_overflow = skipped_overflow.saturating_add(1);
            continue;
        }
        out.push((path, rel, in_community));
    }

    // Visit non-community user subdirectories before `community/` so user files always claim
    // slots before the 1,000-file cap.
    subdirs.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    for (sub_path, child_is_community) in subdirs {
        collect_json_files_bounded(
            root,
            &sub_path,
            depth + 1,
            child_is_community,
            out,
            skipped_overflow,
        );
    }
}

fn read_and_parse_spec_file(
    path: &Path,
    rel_label: &str,
    is_community: bool,
) -> Result<crate::fig_specs::schema::NormalizedFigSpec, FigSpecError> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| FigSpecError::Io(e.to_string()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(FigSpecError::Io(
            "refusing non-regular spec file".to_string(),
        ));
    }
    if meta.len() > MAX_SPEC_FILE_BYTES {
        return Err(FigSpecError::FileTooLarge {
            limit: MAX_SPEC_FILE_BYTES,
        });
    }

    let file = File::open(path).map_err(|e| FigSpecError::Io(e.to_string()))?;
    let mut buf = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(4096).min(65_536));
    file.take(MAX_SPEC_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| FigSpecError::Io(e.to_string()))?;

    if u64::try_from(buf.len()).unwrap_or(u64::MAX) > MAX_SPEC_FILE_BYTES {
        return Err(FigSpecError::FileTooLarge {
            limit: MAX_SPEC_FILE_BYTES,
        });
    }

    parse_fig_spec_bytes(&buf, rel_label, is_community)
}

/// Ensures `completions_dir` exists and reveals it in the OS file manager.
///
/// MUST be invoked off the UI thread (e.g. via `spawn_open_completions_dir`).
pub fn open_completions_dir_in_os(completions_dir: &Path) -> Result<(), std::io::Error> {
    std::fs::create_dir_all(completions_dir)?;
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(completions_dir)
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(completions_dir)
            .spawn()?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(completions_dir)
            .spawn()?;
        Ok(())
    }
}

/// Spawns [`open_completions_dir_in_os`] off the UI thread and reports success or failure via `on_result`.
pub fn spawn_open_completions_dir<F>(
    completions_dir: PathBuf,
    runtime: Option<&tokio::runtime::Handle>,
    on_result: F,
) where
    F: FnOnce(Result<(), String>) + Send + 'static,
{
    if let Some(rt) = runtime {
        rt.spawn_blocking(move || {
            let res = open_completions_dir_in_os(&completions_dir).map_err(|err| {
                tracing::warn!(
                    dir = %completions_dir.display(),
                    error = %err,
                    "failed to open completions directory in OS file manager"
                );
                err.to_string()
            });
            on_result(res);
        });
        return;
    }

    let dir_for_thread = completions_dir.clone();
    let on_result = std::sync::Mutex::new(Some(on_result));
    let on_result_arc = Arc::new(on_result);
    let cb_for_thread = Arc::clone(&on_result_arc);

    if let Err(err) = std::thread::Builder::new()
        .name("pawsh-open-completions-dir".to_string())
        .spawn(move || {
            let res = open_completions_dir_in_os(&dir_for_thread).map_err(|io_err| {
                tracing::warn!(
                    dir = %dir_for_thread.display(),
                    error = %io_err,
                    "failed to open completions directory in OS file manager"
                );
                io_err.to_string()
            });
            if let Ok(mut guard) = cb_for_thread.lock()
                && let Some(cb) = guard.take()
            {
                cb(res);
            }
        })
    {
        tracing::warn!(
            dir = %completions_dir.display(),
            error = %err,
            "failed to spawn thread to open completions directory"
        );
        if let Ok(mut guard) = on_result_arc.lock()
            && let Some(cb) = guard.take()
        {
            cb(Err(format!("failed to spawn background task: {err}")));
        }
    }
}
