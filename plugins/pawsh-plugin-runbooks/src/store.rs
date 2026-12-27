//! Atomic off-UI-thread JSON persistence, bounded file I/O, and Skip/Overwrite/Rename import
//! conflict resolution for `pawsh.runbooks`.

use crate::markdown::{export_runbook_markdown, parse_runbook_markdown_bytes};
use crate::model::{
    MAX_RUNBOOK_FILE_BYTES, MAX_RUNBOOK_STEPS, MAX_RUNBOOKS_COUNT, Runbook,
    RunbookImportConflictPolicy, default_starter_runbooks,
};
use crate::warp_yaml::parse_warp_yaml_bytes;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

/// Filename under `<config_root>` holding the user's runbooks library.
pub const RUNBOOKS_STORE_FILENAME: &str = "runbooks.json";

/// Schema version for local `runbooks.json` and encrypted Cloud Sync runbook bundles.
pub const RUNBOOKS_SCHEMA_VERSION: u32 = 1;

/// On-disk and sync-payload JSON envelope for the runbooks library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunbooksBundle {
    pub schema_version: u32,
    pub runbooks: Vec<Runbook>,
}

impl RunbooksBundle {
    #[must_use]
    pub fn new(runbooks: Vec<Runbook>) -> Self {
        Self {
            schema_version: RUNBOOKS_SCHEMA_VERSION,
            runbooks,
        }
    }
}

/// Summary returned after merging imported runbooks into an existing library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportMergeSummary {
    pub added: usize,
    pub overwritten: usize,
    pub renamed: usize,
    pub skipped: usize,
}

impl ImportMergeSummary {
    #[must_use]
    pub const fn applied_count(self) -> usize {
        self.added + self.overwritten + self.renamed
    }
}

/// Errors produced by [`RunbooksStore`] I/O, size bounds, or parsing.
#[derive(Debug, Error)]
pub enum RunbooksStoreError {
    #[error("file exceeds maximum allowed size of {max_bytes} bytes: {}", path.display())]
    FileTooLarge { path: PathBuf, max_bytes: usize },
    #[error("I/O error at {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid runbooks JSON at {}: {detail}", path.display())]
    InvalidJson { path: PathBuf, detail: String },
    #[error("unsupported runbooks schema version {version}")]
    UnsupportedSchema { version: u32 },
    #[error("library exceeds maximum allowed limit of {max_count} runbooks")]
    TooManyRunbooks { max_count: usize },
    #[error("runbook `{runbook_name}` exceeds maximum allowed limit of {max_steps} steps")]
    TooManySteps {
        runbook_name: String,
        max_steps: usize,
    },
    #[error("{0}")]
    Markdown(#[from] crate::markdown::MarkdownRunbookError),
    #[error("{0}")]
    WarpYaml(#[from] crate::warp_yaml::WarpYamlError),
}

/// Returns the canonical path `<config_root>/runbooks.json`.
#[must_use]
pub fn default_store_path(config_root: &Path) -> PathBuf {
    config_root.join(RUNBOOKS_STORE_FILENAME)
}

/// Reads at most `MAX_RUNBOOK_FILE_BYTES + 1` bytes from `path` using bounded `Read::take`,
/// returning [`RunbooksStoreError::FileTooLarge`] without buffering oversized files in RAM.
pub fn read_file_bounded(path: &Path) -> Result<Vec<u8>, RunbooksStoreError> {
    let file = File::open(path).map_err(|source| RunbooksStoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if let Ok(meta) = file.metadata()
        && meta.len() > MAX_RUNBOOK_FILE_BYTES as u64
    {
        return Err(RunbooksStoreError::FileTooLarge {
            path: path.to_path_buf(),
            max_bytes: MAX_RUNBOOK_FILE_BYTES,
        });
    }
    let mut buf = Vec::new();
    let limit = (MAX_RUNBOOK_FILE_BYTES + 1) as u64;
    file.take(limit)
        .read_to_end(&mut buf)
        .map_err(|source| RunbooksStoreError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    if buf.len() > MAX_RUNBOOK_FILE_BYTES {
        return Err(RunbooksStoreError::FileTooLarge {
            path: path.to_path_buf(),
            max_bytes: MAX_RUNBOOK_FILE_BYTES,
        });
    }
    Ok(buf)
}

/// Validates that `runbooks` respects both [`MAX_RUNBOOKS_COUNT`] and per-runbook
/// [`MAX_RUNBOOK_STEPS`].
pub fn validate_runbooks_limits(runbooks: &[Runbook]) -> Result<(), RunbooksStoreError> {
    if runbooks.len() > MAX_RUNBOOKS_COUNT {
        return Err(RunbooksStoreError::TooManyRunbooks {
            max_count: MAX_RUNBOOKS_COUNT,
        });
    }
    for rb in runbooks {
        if rb.steps.len() > MAX_RUNBOOK_STEPS {
            return Err(RunbooksStoreError::TooManySteps {
                runbook_name: rb.name.clone(),
                max_steps: MAX_RUNBOOK_STEPS,
            });
        }
    }
    Ok(())
}

/// Loads the persisted runbooks library from `path`, seeding curated starter runbooks ONLY when
/// `path` does not exist (`ErrorKind::NotFound`). All other I/O or JSON errors are propagated.
pub fn load_library(path: &Path) -> Result<Vec<Runbook>, RunbooksStoreError> {
    match read_file_bounded(path) {
        Ok(bytes) => {
            let bundle: RunbooksBundle =
                serde_json::from_slice(&bytes).map_err(|err| RunbooksStoreError::InvalidJson {
                    path: path.to_path_buf(),
                    detail: err.to_string(),
                })?;
            if bundle.schema_version != RUNBOOKS_SCHEMA_VERSION {
                return Err(RunbooksStoreError::UnsupportedSchema {
                    version: bundle.schema_version,
                });
            }
            validate_runbooks_limits(&bundle.runbooks)?;
            Ok(bundle.runbooks)
        }
        Err(RunbooksStoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            Ok(default_starter_runbooks())
        }
        Err(err) => Err(err),
    }
}

/// Atomically persists `runbooks` as pretty JSON to `path` via [`pawsh_core::fs::atomic_write`].
pub fn save_library_atomic(path: &Path, runbooks: &[Runbook]) -> Result<(), RunbooksStoreError> {
    validate_runbooks_limits(runbooks)?;
    let bundle = RunbooksBundle::new(runbooks.to_vec());
    let json =
        serde_json::to_vec_pretty(&bundle).map_err(|err| RunbooksStoreError::InvalidJson {
            path: path.to_path_buf(),
            detail: err.to_string(),
        })?;
    pawsh_core::fs::atomic_write(path, &json).map_err(|source| RunbooksStoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Imports a native Markdown runbook file from disk with strict 4 MiB bounds.
pub fn import_markdown_file(path: &Path) -> Result<Runbook, RunbooksStoreError> {
    let bytes = read_file_bounded(path)?;
    let fallback_name = path.file_stem().and_then(|s| s.to_str());
    Ok(parse_runbook_markdown_bytes(&bytes, fallback_name)?)
}

/// Imports a Warp workflow YAML file (single or multi-document) from disk with strict 4 MiB bounds.
pub fn import_warp_yaml_file(path: &Path) -> Result<Vec<Runbook>, RunbooksStoreError> {
    let bytes = read_file_bounded(path)?;
    Ok(parse_warp_yaml_bytes(&bytes)?)
}

/// Atomically exports `runbook` to a native `.md` Markdown file at `path`.
pub fn export_markdown_file(path: &Path, runbook: &Runbook) -> Result<(), RunbooksStoreError> {
    let md = export_runbook_markdown(runbook);
    pawsh_core::fs::atomic_write(path, md.as_bytes()).map_err(|source| RunbooksStoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Merges `incoming` runbooks into `existing` honoring `policy` (`Skip`, `Overwrite`, `Rename`),
/// matching collisions by either identical `id` or case-insensitive `name`.
pub fn merge_imported_runbooks(
    existing: &mut Vec<Runbook>,
    incoming: Vec<Runbook>,
    policy: RunbookImportConflictPolicy,
) -> Result<ImportMergeSummary, RunbooksStoreError> {
    let mut summary = ImportMergeSummary::default();

    for mut rb in incoming {
        if rb.steps.len() > MAX_RUNBOOK_STEPS {
            return Err(RunbooksStoreError::TooManySteps {
                runbook_name: rb.name,
                max_steps: MAX_RUNBOOK_STEPS,
            });
        }
        let collision_idx = existing
            .iter()
            .position(|e| e.id == rb.id || e.name.eq_ignore_ascii_case(&rb.name));

        match (collision_idx, policy) {
            (None, _) => {
                if existing.len() >= MAX_RUNBOOKS_COUNT {
                    return Err(RunbooksStoreError::TooManyRunbooks {
                        max_count: MAX_RUNBOOKS_COUNT,
                    });
                }
                existing.push(rb);
                summary.added += 1;
            }
            (Some(_), RunbookImportConflictPolicy::Skip) => {
                summary.skipped += 1;
            }
            (Some(idx), RunbookImportConflictPolicy::Overwrite) => {
                // Preserve stable slot ID when overwriting by matching name so selected ID stays valid.
                rb.id.clone_from(&existing[idx].id);
                existing[idx] = rb;
                summary.overwritten += 1;
            }
            (Some(_), RunbookImportConflictPolicy::Rename) => {
                if existing.len() >= MAX_RUNBOOKS_COUNT {
                    return Err(RunbooksStoreError::TooManyRunbooks {
                        max_count: MAX_RUNBOOKS_COUNT,
                    });
                }
                rb.id = Uuid::new_v4().simple().to_string();
                rb.name = next_unique_name(&rb.name, existing);
                existing.push(rb);
                summary.renamed += 1;
            }
        }
    }

    Ok(summary)
}

fn next_unique_name(base: &str, existing: &[Runbook]) -> String {
    let trimmed = base.trim();
    for suffix in 2usize..=10_000 {
        let candidate = format!("{trimmed} ({suffix})");
        if !existing
            .iter()
            .any(|e| e.name.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    format!("{trimmed} ({})", Uuid::new_v4().simple())
}
