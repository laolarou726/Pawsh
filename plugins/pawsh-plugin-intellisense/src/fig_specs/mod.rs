//! External Fig / withfig JSON completion specs and opt-in Community Spec Pack management.
//!
//! # Architecture
//! - [`schema`]: Pure serde deserialization, depth-capped normalization, and strict security
//!   stripping of untrusted `generators[].script` / `generators[].custom` fields (Pawsh NEVER
//!   executes shell scripts from untrusted JSON completion specs).
//! - [`loader`]: Bounded off-UI-thread directory scanner (`<config>/completions/` + `community/`),
//!   enforcing max 1,000 files and max 1 MiB per file, collecting errors cleanly for UI display.
//! - [`matcher`]: Command-line state resolver & completion collectors upholding the strict
//!   **Precedence Invariant** (native Rust specs always beat Fig JSON specs for the same
//!   command, subcommand, or option).
//! - [`pack_download`]: Opt-in pure-Rust (`reqwest` + `rustls` + `ring`) Community Spec Pack
//!   downloader with mandatory SHA-256 checksum verification before extraction, anti-zip-bomb
//!   decompressed caps, strict `.json`-only path sanitization, atomic staging swap, and cancel.

pub mod loader;
pub mod matcher;
pub mod pack_download;
pub mod schema;

#[cfg(test)]
mod tests;

pub use loader::{
    FigLoadReport, FigSpecLoadError, LoadedFigCatalog, MAX_REPORTED_ERRORS, MAX_SPEC_FILE_BYTES,
    MAX_SPEC_FILES, load_fig_specs_from_dir, open_completions_dir_in_os,
    spawn_open_completions_dir,
};
pub use matcher::{
    FigCommandCollectParams, FigEvalContextParams, FigEvalPlan, FigOptionCollectParams,
    FigPathRequest, FigSubcommandCollectParams, FigSuggestionCollectParams, ResolvedFigContext,
    TIER_FIG_ACTIVE_FLAG, TIER_FIG_AUGMENT_FLAG, TIER_FIG_AUGMENT_SUBCOMMAND,
    TIER_FIG_COMMAND_SPEC, TIER_FIG_MANUAL_FLAG, TIER_FIG_PROACTIVE_FLAG, TIER_FIG_SUBCOMMAND,
    TIER_FIG_SUGGESTION_VALUE, collect_fig_arg_suggestions, collect_fig_command_completions,
    collect_fig_options, collect_fig_subcommands, evaluate_fig_context,
    fig_descended_into_missing_subcommand, native_flag_skip_set, native_subcommand_skip_set,
    resolve_fig_command_context, resolve_for_command,
};
pub use pack_download::{
    CommunityPackManifest, InstalledCommunityPack, MAX_ARCHIVE_ENTRIES, MAX_PACK_ARCHIVE_BYTES,
    MAX_PACK_DECOMPRESSED_BYTES, MAX_PACK_MANIFEST_BYTES, MAX_SINGLE_SPEC_BYTES,
    PACK_META_FILENAME, PackCancelToken, PackDownloadError, PackDownloadOptions,
    PackDownloadStatus, PackInstallOutcome, download_and_install_community_pack,
    normalize_sha256_hex, read_installed_pack_meta, remove_installed_community_pack,
    sanitize_archive_json_path, validate_pack_url, validate_pack_url_with_policy,
};
pub use schema::{
    FigArgSpec, FigCommandSpec, FigOptionSpec, FigRepeatPolicy, FigSpecError, FigSubcommandSpec,
    FigSuggestion, FigTemplate, MAX_ARGS_PER_NODE, MAX_OPTIONS_PER_NODE, MAX_STRING_BYTES,
    MAX_SUBCOMMAND_DEPTH, MAX_SUBCOMMANDS_PER_NODE, MAX_SUGGESTIONS_PER_ARG, NormalizedFigSpec,
    parse_fig_spec_bytes, parse_fig_spec_str,
};

use parking_lot::RwLock;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Thread-safe registry managing loaded Fig JSON specs, background reload coordination, and
/// active Community Spec Pack download status.
pub struct FigSpecRegistry {
    catalog: RwLock<Arc<LoadedFigCatalog>>,
    completions_dir: RwLock<PathBuf>,
    revision: AtomicU64,
    reload_generation: AtomicU64,
    pack_status: RwLock<PackDownloadStatus>,
    active_cancel: RwLock<Option<PackCancelToken>>,
    open_dir_error: RwLock<Option<String>>,
}

impl Default for FigSpecRegistry {
    fn default() -> Self {
        Self::new(crate::config::default_completions_dir())
    }
}

impl FigSpecRegistry {
    #[must_use]
    pub fn new(completions_dir: PathBuf) -> Self {
        let initial = LoadedFigCatalog {
            report: FigLoadReport {
                completions_dir: completions_dir.clone(),
                ..FigLoadReport::default()
            },
            ..LoadedFigCatalog::default()
        };
        Self {
            catalog: RwLock::new(Arc::new(initial)),
            completions_dir: RwLock::new(completions_dir),
            revision: AtomicU64::new(0),
            reload_generation: AtomicU64::new(0),
            pack_status: RwLock::new(PackDownloadStatus::Idle),
            active_cancel: RwLock::new(None),
            open_dir_error: RwLock::new(None),
        }
    }

    #[inline]
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn completions_dir(&self) -> PathBuf {
        self.completions_dir.read().clone()
    }

    pub fn set_completions_dir(&self, dir: PathBuf) {
        self.completions_dir.write().clone_from(&dir);
        let mut current = (**self.catalog.read()).clone();
        current.report.completions_dir = dir;
        *self.catalog.write() = Arc::new(current);
    }

    #[must_use]
    pub fn catalog(&self) -> Arc<LoadedFigCatalog> {
        Arc::clone(&self.catalog.read())
    }

    #[must_use]
    pub fn report(&self) -> FigLoadReport {
        self.catalog.read().report.clone()
    }

    #[must_use]
    pub fn pack_status(&self) -> PackDownloadStatus {
        self.pack_status.read().clone()
    }

    pub fn set_pack_status(&self, status: PackDownloadStatus) {
        *self.pack_status.write() = status;
    }

    #[must_use]
    pub fn open_dir_error(&self) -> Option<String> {
        self.open_dir_error.read().clone()
    }

    /// Reveals `<config>/completions/` off the UI thread, surfacing any creation/open failure
    /// cleanly to [`Self::open_dir_error`] instead of silently swallowing errors.
    pub fn open_completions_dir_async(
        self: &Arc<Self>,
        runtime: Option<&tokio::runtime::Handle>,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) {
        *self.open_dir_error.write() = None;
        let dir = self.completions_dir();
        let reg = Arc::clone(self);
        spawn_open_completions_dir(dir, runtime, move |res| {
            match res {
                Ok(()) => *reg.open_dir_error.write() = None,
                Err(msg) => *reg.open_dir_error.write() = Some(msg),
            }
            if let Some(n) = notify {
                n.notify_one();
            }
        });
    }

    /// Replaces the in-memory catalog immediately (used by tests and after synchronous reloads).
    pub fn replace_catalog(&self, catalog: LoadedFigCatalog) {
        *self.catalog.write() = Arc::new(catalog);
        self.revision.fetch_add(1, Ordering::Release);
    }

    /// Loads specs synchronously from `dir` and replaces the active catalog (ideal for tests).
    pub fn reload_sync_from(&self, dir: &Path) -> FigLoadReport {
        *self.completions_dir.write() = dir.to_path_buf();
        let catalog = load_fig_specs_from_dir(dir);
        let report = catalog.report.clone();
        self.replace_catalog(catalog);
        report
    }

    /// Spawns a non-blocking off-UI-thread reload of `<config>/completions/` on the Tokio
    /// blocking pool (or a lightweight background thread when no Tokio runtime is synced).
    pub fn reload_async(
        self: &Arc<Self>,
        runtime: Option<&tokio::runtime::Handle>,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) {
        let dir = self.completions_dir();
        let generation = self.reload_generation.fetch_add(1, Ordering::AcqRel) + 1;
        {
            let mut next = (**self.catalog.read()).clone();
            next.report.completions_dir.clone_from(&dir);
            next.report.is_loading = true;
            *self.catalog.write() = Arc::new(next);
        }

        let reg = Arc::clone(self);
        let notify_for_task = notify.clone();
        let task = move || {
            let loaded = load_fig_specs_from_dir(&dir);
            let count = loaded.report.loaded_count;
            let errors = loaded.report.total_error_count;
            // Latest-wins: ignore stale background scan if a newer reload started meanwhile.
            if reg.reload_generation.load(Ordering::Acquire) == generation {
                reg.replace_catalog(loaded);
            }
            if let Some(n) = notify_for_task {
                n.notify_one();
            }
            tracing::debug!(
                dir = %dir.display(),
                loaded_specs = count,
                errors,
                "reloaded external Fig completion specs"
            );
        };

        if let Some(rt) = runtime {
            rt.spawn_blocking(task);
        } else if let Err(err) = std::thread::Builder::new()
            .name("pawsh-fig-specs-loader".to_string())
            .spawn(task)
        {
            tracing::warn!(error = %err, "failed to spawn Fig specs loader thread");
            if self.reload_generation.load(Ordering::Acquire) == generation {
                let mut next = (**self.catalog.read()).clone();
                next.report.is_loading = false;
                next.report.total_error_count = next.report.total_error_count.saturating_add(1);
                if next.report.errors.len() < MAX_REPORTED_ERRORS {
                    next.report.errors.push(FigSpecLoadError {
                        file_name: "<loader>".to_string(),
                        message: format!("failed to spawn spec loader thread: {err}"),
                    });
                }
                self.replace_catalog(next);
            }
            if let Some(n) = notify {
                n.notify_one();
            }
        }
    }

    /// Starts an opt-in Community Spec Pack download in the background, cancelling any prior
    /// in-flight download and reloading specs automatically upon verified installation.
    pub fn start_community_pack_download(
        self: &Arc<Self>,
        manifest_url: String,
        runtime: Option<&tokio::runtime::Handle>,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) {
        self.cancel_community_pack_download();
        let cancel = PackCancelToken::new();
        *self.active_cancel.write() = Some(cancel.clone());
        *self.pack_status.write() = PackDownloadStatus::FetchingManifest;
        if let Some(ref n) = notify {
            n.notify_one();
        }

        let dir = self.completions_dir();
        let reg = Arc::clone(self);
        let opts = PackDownloadOptions::new(manifest_url, dir);
        let rt_for_reload = runtime.cloned();
        let notify_for_fut = notify.clone();

        let fut = async move {
            let notify_progress = notify_for_fut.clone();
            let reg_progress = Arc::clone(&reg);
            let outcome = download_and_install_community_pack(&opts, &cancel, move |status| {
                *reg_progress.pack_status.write() = status;
                if let Some(ref n) = notify_progress {
                    n.notify_one();
                }
            })
            .await;

            match outcome {
                Ok(installed) => {
                    *reg.pack_status.write() = PackDownloadStatus::Completed {
                        version: installed.metadata.version,
                        spec_count: installed.metadata.spec_count,
                    };
                    reg.reload_async(rt_for_reload.as_ref(), notify_for_fut.clone());
                }
                Err(PackDownloadError::Cancelled) => {
                    *reg.pack_status.write() = PackDownloadStatus::Cancelled;
                }
                Err(err) => {
                    tracing::warn!(error = %err, "community completion spec pack download failed");
                    *reg.pack_status.write() = PackDownloadStatus::Failed(err.to_string());
                }
            }
            *reg.active_cancel.write() = None;
            if let Some(n) = notify_for_fut {
                n.notify_one();
            }
        };

        if let Some(rt) = runtime {
            rt.spawn(fut);
        } else {
            let reg_err = Arc::clone(self);
            let notify_err = notify.clone();
            if let Err(err) = std::thread::Builder::new()
                .name("pawsh-fig-pack-download".to_string())
                .spawn(move || {
                    match tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        Ok(rt) => rt.block_on(fut),
                        Err(rt_err) => {
                            tracing::warn!(
                                error = %rt_err,
                                "failed to build Tokio runtime for community spec pack download"
                            );
                            *reg_err.pack_status.write() = PackDownloadStatus::Failed(format!(
                                "failed to initialize download runtime: {rt_err}"
                            ));
                            *reg_err.active_cancel.write() = None;
                            if let Some(n) = notify_err {
                                n.notify_one();
                            }
                        }
                    }
                })
            {
                tracing::warn!(
                    error = %err,
                    "failed to spawn community spec pack download thread"
                );
                *self.pack_status.write() =
                    PackDownloadStatus::Failed(format!("failed to start download task: {err}"));
                *self.active_cancel.write() = None;
                if let Some(n) = notify {
                    n.notify_one();
                }
            }
        }
    }

    /// Cancels any active Community Spec Pack download cooperatively.
    pub fn cancel_community_pack_download(&self) {
        let token = self.active_cancel.write().take();
        if let Some(token) = token {
            token.cancel();
            *self.pack_status.write() = PackDownloadStatus::Cancelled;
        }
    }

    /// Removes the installed Community Spec Pack off the UI thread and reloads external specs.
    pub fn remove_community_pack_async(
        self: &Arc<Self>,
        runtime: Option<&tokio::runtime::Handle>,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) {
        self.cancel_community_pack_download();
        let dir = self.completions_dir();
        let reg = Arc::clone(self);
        let rt_for_reload = runtime.cloned();
        let notify_for_task = notify.clone();
        let task = move || match remove_installed_community_pack(&dir) {
            Ok(_) => {
                *reg.pack_status.write() = PackDownloadStatus::Idle;
                reg.reload_async(rt_for_reload.as_ref(), notify_for_task);
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to remove community completion spec pack");
                *reg.pack_status.write() = PackDownloadStatus::Failed(err.to_string());
                if let Some(n) = notify_for_task {
                    n.notify_one();
                }
            }
        };
        if let Some(rt) = runtime {
            rt.spawn_blocking(task);
        } else if let Err(err) = std::thread::Builder::new()
            .name("pawsh-fig-pack-remove".to_string())
            .spawn(task)
        {
            tracing::warn!(
                error = %err,
                "failed to spawn community spec pack removal thread"
            );
            *self.pack_status.write() =
                PackDownloadStatus::Failed(format!("failed to start pack removal task: {err}"));
            if let Some(n) = notify {
                n.notify_one();
            }
        }
    }

    /// Clears all cached external specs and cancels any in-flight download (called on hot-disable).
    pub fn clear_all(&self) {
        self.cancel_community_pack_download();
        self.reload_generation.fetch_add(1, Ordering::AcqRel);
        let dir = self.completions_dir();
        let empty = LoadedFigCatalog {
            report: FigLoadReport {
                completions_dir: dir,
                ..FigLoadReport::default()
            },
            ..LoadedFigCatalog::default()
        };
        *self.catalog.write() = Arc::new(empty);
        *self.pack_status.write() = PackDownloadStatus::Idle;
        *self.open_dir_error.write() = None;
        self.revision.fetch_add(1, Ordering::Release);
    }
}
