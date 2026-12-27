//! Opt-in, checksum-verified Community Fig Spec Pack downloader and atomic extractor.
//!
//! # Security Guarantees
//! 1. **Pure Rust TLS**: `reqwest` over `rustls` + `ring` (zero OpenSSL / CMake / native TLS).
//! 2. **URL Trust**: Requires `https://` for remote hosts; permits `http://` ONLY on loopback
//!    (`127.0.0.1`, `localhost`, `::1`) for local mirrors & deterministic offline tests. Every
//!    HTTP redirect target is re-validated against the same policy.
//! 3. **Bounded Downloads & Anti-Zip-Bomb**: Hard cap of [`MAX_PACK_ARCHIVE_BYTES`] (25 MiB)
//!    on downloaded archives, [`MAX_PACK_MANIFEST_BYTES`] (256 KiB) on manifests,
//!    [`MAX_SINGLE_SPEC_BYTES`] (1 MiB) per extracted file, and [`MAX_PACK_DECOMPRESSED_BYTES`]
//!    (64 MiB) total decompressed bytes.
//! 4. **Mandatory SHA-256 Verification BEFORE Extraction**: Streams the archive to a temp file
//!    while computing `sha2::Sha256`, verifies exact digest match against the manifest (and any
//!    caller-pinned checksum), and immediately deletes the staging file on mismatch without ever
//!    extracting a single byte.
//! 5. **Strict Archive Sanitization & Atomic Install**: Rejects `../`, absolute paths, Windows
//!    drive prefixes, hidden dotfiles, symlinks, and ANY non-`.json` file entry; extracts into a
//!    temp staging directory under `<config>/completions/` and atomically swaps it into
//!    `<config>/completions/community/`.

use crate::config::COMMUNITY_PACK_SUBDIR;
use crate::fig_specs::loader::{MAX_SPEC_FILE_BYTES, MAX_SPEC_FILES};
use reqwest::redirect::Policy;
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read as _, Write as _};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;
use tokio::io::AsyncWriteExt as _;
use tokio::sync::Notify;
use uuid::Uuid;
use zip::ZipArchive;

/// Maximum permitted manifest JSON payload size (256 KiB).
pub const MAX_PACK_MANIFEST_BYTES: u64 = 256 * 1024;
/// Maximum permitted downloaded `.zip` pack archive size (25 MiB).
pub const MAX_PACK_ARCHIVE_BYTES: u64 = 25 * 1024 * 1024;
/// Maximum permitted total decompressed bytes across all `.json` files (64 MiB anti-zip-bomb cap).
pub const MAX_PACK_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum permitted decompressed size for a single extracted `.json` spec file (1 MiB).
pub const MAX_SINGLE_SPEC_BYTES: u64 = MAX_SPEC_FILE_BYTES;
/// Hard upfront upper bound on total ZIP entries (including directories) to prevent directory-spam DoS.
pub const MAX_ARCHIVE_ENTRIES: usize = MAX_SPEC_FILES * 4;
/// Maximum nesting depth for safe relative paths inside a community pack archive.
const MAX_ARCHIVE_PATH_DEPTH: usize = 2;
/// Metadata filename persisted inside `<config>/completions/community/`.
pub const PACK_META_FILENAME: &str = ".pack-meta.json";

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: usize = 5;

static RUSTLS_PROVIDER_INIT: Once = Once::new();

#[expect(
    deprecated,
    reason = "pure-Rust ring provider avoids aws-lc-sys/CMake/NASM across all CI targets"
)]
fn ensure_rustls_ring_provider() {
    RUSTLS_PROVIDER_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Errors produced during community spec pack download, verification, extraction, or removal.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum PackDownloadError {
    #[error("untrusted or invalid URL: {0}")]
    InvalidUrl(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("request timed out")]
    Timeout,
    #[error("HTTP status {status} from {url}")]
    HttpStatus { status: u16, url: String },
    #[error("invalid pack manifest: {0}")]
    InvalidManifest(String),
    #[error("manifest is missing a valid 64-character SHA-256 checksum")]
    MissingChecksum,
    #[error("SHA-256 checksum mismatch (expected {expected}, got {actual})")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("archive exceeded maximum allowed size ({limit} bytes)")]
    ArchiveTooLarge { limit: u64 },
    #[error("decompressed pack exceeded safety cap ({limit} bytes)")]
    DecompressedTooLarge { limit: u64 },
    #[error("archive contains too many files (limit {limit})")]
    TooManyFiles { limit: usize },
    #[error("rejected unsafe archive entry: {0}")]
    UnsafeArchiveEntry(String),
    #[error("rejected non-JSON archive entry: {0}")]
    NonJsonArchiveEntry(String),
    #[error("invalid ZIP archive: {0}")]
    InvalidArchive(String),
    #[error("download cancelled")]
    Cancelled,
    #[error("I/O error: {0}")]
    Io(String),
}

fn default_schema_version() -> u32 {
    1
}

/// JSON manifest document describing a checksum-pinned Community Spec Pack release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommunityPackManifest {
    #[serde(rename = "schemaVersion", default = "default_schema_version")]
    pub schema_version: u32,
    pub version: String,
    #[serde(rename = "publishedAt", default)]
    pub published_at: String,
    #[serde(rename = "packUrl")]
    pub pack_url: String,
    pub sha256: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(rename = "specCount", default)]
    pub spec_count: Option<usize>,
}

/// Metadata persisted inside `<config>/completions/community/.pack-meta.json` after verified install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledCommunityPack {
    pub version: String,
    pub sha256: String,
    pub manifest_url: String,
    pub spec_count: usize,
    pub installed_at_unix: u64,
}

/// Live UI-observable progress/status for an active or completed Community Spec Pack download.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PackDownloadStatus {
    #[default]
    Idle,
    FetchingManifest,
    Downloading {
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    VerifyingChecksum,
    Extracting,
    Completed {
        version: String,
        spec_count: usize,
    },
    Cancelled,
    Failed(String),
}

impl PackDownloadStatus {
    #[inline]
    #[must_use]
    pub const fn is_in_progress(&self) -> bool {
        matches!(
            self,
            Self::FetchingManifest
                | Self::Downloading { .. }
                | Self::VerifyingChecksum
                | Self::Extracting
        )
    }
}

/// Cooperative cancellation handle shared between UI cancel actions and async download tasks.
#[derive(Clone, Debug, Default)]
pub struct PackCancelToken {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl PackCancelToken {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    #[inline]
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    pub async fn wait_cancelled(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            notified.await;
        }
    }
}

/// Configuration knobs for a single Community Spec Pack download & installation run.
#[derive(Clone, Debug)]
pub struct PackDownloadOptions {
    pub manifest_url: String,
    pub completions_dir: PathBuf,
    /// Optional extra pinned SHA-256 digest that MUST match the manifest and downloaded archive.
    pub pinned_sha256: Option<String>,
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub max_archive_bytes: u64,
    pub max_decompressed_bytes: u64,
}

impl PackDownloadOptions {
    #[must_use]
    pub fn new(manifest_url: impl Into<String>, completions_dir: PathBuf) -> Self {
        Self {
            manifest_url: manifest_url.into(),
            completions_dir,
            pinned_sha256: None,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            max_archive_bytes: MAX_PACK_ARCHIVE_BYTES,
            max_decompressed_bytes: MAX_PACK_DECOMPRESSED_BYTES,
        }
    }
}

/// Outcome of a successfully verified and atomically installed Community Spec Pack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackInstallOutcome {
    pub metadata: InstalledCommunityPack,
    pub community_dir: PathBuf,
}

struct TempFileGuard(Option<PathBuf>);

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

struct TempDirGuard(Option<PathBuf>);

impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[inline]
fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    let lower = trimmed.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return true;
    }
    trimmed.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

#[inline]
fn is_loopback_url(url: &Url) -> bool {
    url.host_str().is_some_and(is_loopback_host)
}

/// Validates a pack URL under explicit loopback policy:
/// - When `allow_loopback == true` (user explicitly configured a loopback manifest URL for a
///   local mirror or offline test): permits `https://` or loopback `http://`.
/// - When `allow_loopback == false` (remote `https://` manifest): strictly requires `https://`
///   AND a non-loopback host to prevent HTTPS-to-HTTP downgrades and remote-to-loopback SSRF.
pub fn validate_pack_url_with_policy(
    raw_url: &str,
    allow_loopback: bool,
) -> Result<Url, PackDownloadError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(PackDownloadError::InvalidUrl(raw_url.to_string()));
    }
    let parsed =
        Url::parse(trimmed).map_err(|_| PackDownloadError::InvalidUrl(raw_url.to_string()))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(PackDownloadError::InvalidUrl(raw_url.to_string()));
    }
    let Some(host) = parsed.host_str() else {
        return Err(PackDownloadError::InvalidUrl(raw_url.to_string()));
    };
    let host_is_loopback = is_loopback_host(host);
    match parsed.scheme() {
        "https" if allow_loopback || !host_is_loopback => Ok(parsed),
        "http" if allow_loopback && host_is_loopback => Ok(parsed),
        _ => Err(PackDownloadError::InvalidUrl(raw_url.to_string())),
    }
}

/// Validates a user-configured manifest URL (`https://` for remote hosts, or `http://` strictly
/// on loopback hosts for local mirrors and deterministic offline tests).
pub fn validate_pack_url(raw_url: &str) -> Result<Url, PackDownloadError> {
    validate_pack_url_with_policy(raw_url, true)
}

/// Validates and normalizes a 64-character lowercase hexadecimal SHA-256 digest.
pub fn normalize_sha256_hex(raw: &str) -> Result<String, PackDownloadError> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(PackDownloadError::MissingChecksum);
    }
    Ok(trimmed.to_ascii_lowercase())
}

fn build_pack_http_client(
    opts: &PackDownloadOptions,
    allow_loopback: bool,
) -> Result<Client, PackDownloadError> {
    ensure_rustls_ring_provider();
    let redirect_policy = Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error(std::io::Error::other("too many redirects"));
        }
        if let Err(err) = validate_pack_url_with_policy(attempt.url().as_str(), allow_loopback) {
            return attempt.error(std::io::Error::other(err.to_string()));
        }
        attempt.follow()
    });

    let mut builder = Client::builder()
        .user_agent(format!("Pawsh/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(opts.connect_timeout)
        .timeout(opts.request_timeout)
        .redirect(redirect_policy);

    // Avoid system proxy interference on loopback test/mirror URLs.
    if allow_loopback {
        builder = builder.no_proxy();
    }

    builder
        .build()
        .map_err(|err| PackDownloadError::Network(err.to_string()))
}

fn map_reqwest_error(err: &reqwest::Error) -> PackDownloadError {
    if err.is_timeout() {
        PackDownloadError::Timeout
    } else {
        PackDownloadError::Network(err.to_string())
    }
}

/// Downloads, SHA-256 verifies, sanitizes, and atomically installs a Community Spec Pack into
/// `<completions_dir>/community/`.
pub async fn download_and_install_community_pack<F>(
    opts: &PackDownloadOptions,
    cancel: &PackCancelToken,
    mut on_status: F,
) -> Result<PackInstallOutcome, PackDownloadError>
where
    F: FnMut(PackDownloadStatus),
{
    if cancel.is_cancelled() {
        return Err(PackDownloadError::Cancelled);
    }

    let manifest_url = validate_pack_url(&opts.manifest_url)?;
    let allow_loopback = is_loopback_url(&manifest_url);
    let pinned_digest = match opts.pinned_sha256.as_deref() {
        Some(raw) => Some(normalize_sha256_hex(raw)?),
        None => None,
    };
    let client = build_pack_http_client(opts, allow_loopback)?;

    // 1. Fetch & parse manifest JSON (bounded to 256 KiB).
    on_status(PackDownloadStatus::FetchingManifest);
    let manifest_bytes = fetch_bounded_bytes(
        &client,
        manifest_url.clone(),
        MAX_PACK_MANIFEST_BYTES,
        cancel,
    )
    .await?;
    let manifest: CommunityPackManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|err| PackDownloadError::InvalidManifest(err.to_string()))?;

    let expected_sha256 = normalize_sha256_hex(&manifest.sha256)?;
    if let Some(pinned) = pinned_digest
        && pinned != expected_sha256
    {
        return Err(PackDownloadError::ChecksumMismatch {
            expected: pinned,
            actual: expected_sha256,
        });
    }

    let version = manifest.version.trim().to_string();
    if version.is_empty() || version.len() > 64 {
        return Err(PackDownloadError::InvalidManifest(
            "manifest version is empty or too long".to_string(),
        ));
    }

    let resolved_pack_url = manifest_url
        .join(manifest.pack_url.trim())
        .map_err(|_| PackDownloadError::InvalidUrl(manifest.pack_url.clone()))?;
    let pack_url = validate_pack_url_with_policy(resolved_pack_url.as_str(), allow_loopback)?;

    if let Some(declared_size) = manifest.size
        && declared_size > opts.max_archive_bytes
    {
        return Err(PackDownloadError::ArchiveTooLarge {
            limit: opts.max_archive_bytes,
        });
    }

    // 2. Ensure `<completions_dir>` exists and stream archive into a temp staging file while
    //    incrementally hashing SHA-256.
    tokio::fs::create_dir_all(&opts.completions_dir)
        .await
        .map_err(|e| PackDownloadError::Io(e.to_string()))?;

    let staging_zip_path = opts
        .completions_dir
        .join(format!(".pack-download-{}.zip.part", Uuid::new_v4()));
    let _zip_guard = TempFileGuard::new(staging_zip_path.clone());

    let mut resp = tokio::select! {
        biased;
        () = cancel.wait_cancelled() => return Err(PackDownloadError::Cancelled),
        res = client.get(pack_url.clone()).send() => res.map_err(|e| map_reqwest_error(&e))?,
    };

    if resp.status() != StatusCode::OK {
        return Err(PackDownloadError::HttpStatus {
            status: resp.status().as_u16(),
            url: pack_url.to_string(),
        });
    }

    let total_bytes = resp.content_length().or(manifest.size);
    if let Some(cl) = total_bytes
        && cl > opts.max_archive_bytes
    {
        return Err(PackDownloadError::ArchiveTooLarge {
            limit: opts.max_archive_bytes,
        });
    }

    let mut out_file = tokio::fs::File::create(&staging_zip_path)
        .await
        .map_err(|e| PackDownloadError::Io(e.to_string()))?;
    let mut hasher = Sha256::new();
    let mut downloaded_bytes = 0u64;
    on_status(PackDownloadStatus::Downloading {
        downloaded_bytes: 0,
        total_bytes,
    });

    loop {
        let next_chunk = tokio::select! {
            biased;
            () = cancel.wait_cancelled() => return Err(PackDownloadError::Cancelled),
            chunk = resp.chunk() => chunk.map_err(|e| map_reqwest_error(&e))?,
        };
        let Some(chunk) = next_chunk else {
            break;
        };
        downloaded_bytes =
            downloaded_bytes.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if downloaded_bytes > opts.max_archive_bytes {
            return Err(PackDownloadError::ArchiveTooLarge {
                limit: opts.max_archive_bytes,
            });
        }
        hasher.update(&chunk);
        out_file
            .write_all(&chunk)
            .await
            .map_err(|e| PackDownloadError::Io(e.to_string()))?;
        on_status(PackDownloadStatus::Downloading {
            downloaded_bytes,
            total_bytes,
        });
    }

    out_file
        .flush()
        .await
        .map_err(|e| PackDownloadError::Io(e.to_string()))?;
    drop(out_file);

    // 3. Mandatory SHA-256 verification BEFORE touching or opening the archive.
    on_status(PackDownloadStatus::VerifyingChecksum);
    let actual_sha256 = hex::encode(hasher.finalize());
    if actual_sha256 != expected_sha256 {
        return Err(PackDownloadError::ChecksumMismatch {
            expected: expected_sha256,
            actual: actual_sha256,
        });
    }

    if cancel.is_cancelled() {
        return Err(PackDownloadError::Cancelled);
    }

    // 4. Sanitized extraction into temp staging dir + atomic swap into `<completions_dir>/community/`.
    on_status(PackDownloadStatus::Extracting);
    let zip_for_extract = staging_zip_path.clone();
    let completions_dir = opts.completions_dir.clone();
    let max_decompressed = opts.max_decompressed_bytes;
    let cancel_for_extract = cancel.clone();
    let meta_template = InstalledCommunityPack {
        version: version.clone(),
        sha256: actual_sha256,
        manifest_url: opts.manifest_url.clone(),
        spec_count: 0,
        installed_at_unix: unix_timestamp_secs(),
    };

    let outcome = tokio::task::spawn_blocking(move || {
        extract_verified_zip_atomically(
            &zip_for_extract,
            &completions_dir,
            max_decompressed,
            &cancel_for_extract,
            meta_template,
        )
    })
    .await
    .map_err(|e| PackDownloadError::Io(format!("extraction task failed: {e}")))??;

    on_status(PackDownloadStatus::Completed {
        version: outcome.metadata.version.clone(),
        spec_count: outcome.metadata.spec_count,
    });
    Ok(outcome)
}

async fn fetch_bounded_bytes(
    client: &Client,
    url: Url,
    max_bytes: u64,
    cancel: &PackCancelToken,
) -> Result<Vec<u8>, PackDownloadError> {
    let mut resp = tokio::select! {
        biased;
        () = cancel.wait_cancelled() => return Err(PackDownloadError::Cancelled),
        res = client.get(url.clone()).send() => res.map_err(|e| map_reqwest_error(&e))?,
    };
    if resp.status() != StatusCode::OK {
        return Err(PackDownloadError::HttpStatus {
            status: resp.status().as_u16(),
            url: url.to_string(),
        });
    }
    if let Some(cl) = resp.content_length()
        && cl > max_bytes
    {
        return Err(PackDownloadError::ArchiveTooLarge { limit: max_bytes });
    }

    let mut buf = Vec::new();
    loop {
        let next_chunk = tokio::select! {
            biased;
            () = cancel.wait_cancelled() => return Err(PackDownloadError::Cancelled),
            chunk = resp.chunk() => chunk.map_err(|e| map_reqwest_error(&e))?,
        };
        let Some(chunk) = next_chunk else {
            break;
        };
        let next_len = u64::try_from(buf.len().saturating_add(chunk.len())).unwrap_or(u64::MAX);
        if next_len > max_bytes {
            return Err(PackDownloadError::ArchiveTooLarge { limit: max_bytes });
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Strictly validates an archive entry path, allowing ONLY clean relative `.json` file paths
/// without traversal (`..`), absolute roots, drive prefixes, hidden dotfiles, or control chars.
pub fn sanitize_archive_json_path(
    raw_name: &str,
    enclosed_name: Option<&Path>,
) -> Result<PathBuf, PackDownloadError> {
    if raw_name.is_empty()
        || raw_name.contains('\0')
        || raw_name.starts_with('/')
        || raw_name.starts_with('\\')
    {
        return Err(PackDownloadError::UnsafeArchiveEntry(raw_name.to_string()));
    }
    let Some(rel) = enclosed_name else {
        return Err(PackDownloadError::UnsafeArchiveEntry(raw_name.to_string()));
    };

    let mut clean = PathBuf::new();
    let mut depth = 0usize;
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.is_empty()
                    || s.starts_with('.')
                    || s.contains(':')
                    || s.chars().any(char::is_control)
                {
                    return Err(PackDownloadError::UnsafeArchiveEntry(raw_name.to_string()));
                }
                depth += 1;
                if depth > MAX_ARCHIVE_PATH_DEPTH {
                    return Err(PackDownloadError::UnsafeArchiveEntry(raw_name.to_string()));
                }
                clean.push(part);
            }
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => {
                return Err(PackDownloadError::UnsafeArchiveEntry(raw_name.to_string()));
            }
        }
    }

    if clean.as_os_str().is_empty() {
        return Err(PackDownloadError::UnsafeArchiveEntry(raw_name.to_string()));
    }
    let is_json = clean
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if !is_json {
        return Err(PackDownloadError::NonJsonArchiveEntry(raw_name.to_string()));
    }
    Ok(clean)
}

fn is_zip_entry_symlink<R: std::io::Read>(entry: &zip::read::ZipFile<'_, R>) -> bool {
    if entry.is_symlink() {
        return true;
    }
    // Also inspect Unix mode bits (`S_IFLNK = 0o120000`) directly as defense in depth.
    if let Some(mode) = entry.unix_mode()
        && (mode & 0o170_000) == 0o120_000
    {
        return true;
    }
    false
}

fn extract_verified_zip_atomically(
    zip_path: &Path,
    completions_dir: &Path,
    max_decompressed_bytes: u64,
    cancel: &PackCancelToken,
    mut metadata: InstalledCommunityPack,
) -> Result<PackInstallOutcome, PackDownloadError> {
    let file = File::open(zip_path).map_err(|e| PackDownloadError::Io(e.to_string()))?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| PackDownloadError::InvalidArchive(e.to_string()))?;

    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(PackDownloadError::TooManyFiles {
            limit: MAX_ARCHIVE_ENTRIES,
        });
    }

    let staging_dir = completions_dir.join(format!(".community-staging-{}", Uuid::new_v4()));
    fs::create_dir_all(&staging_dir).map_err(|e| PackDownloadError::Io(e.to_string()))?;
    let mut staging_guard = TempDirGuard::new(staging_dir.clone());

    let mut extracted_files = 0usize;
    let mut total_decompressed = 0u64;
    let mut seen_rel_paths: HashSet<String> = HashSet::new();

    for idx in 0..archive.len() {
        if cancel.is_cancelled() {
            return Err(PackDownloadError::Cancelled);
        }

        let entry = archive
            .by_index(idx)
            .map_err(|e| PackDownloadError::InvalidArchive(e.to_string()))?;
        let raw_name = entry
            .name()
            .map_err(|e| PackDownloadError::InvalidArchive(e.to_string()))?
            .into_owned();

        if is_zip_entry_symlink(&entry) {
            return Err(PackDownloadError::UnsafeArchiveEntry(raw_name));
        }

        if entry.is_dir() {
            // Still reject traversal directory entries (e.g. `../evil/`).
            if raw_name.contains("..")
                || raw_name.starts_with('/')
                || raw_name.starts_with('\\')
                || entry.enclosed_name().is_none()
            {
                return Err(PackDownloadError::UnsafeArchiveEntry(raw_name));
            }
            continue;
        }

        let safe_rel = sanitize_archive_json_path(&raw_name, entry.enclosed_name().as_deref())?;
        let dedup_key = safe_rel.to_string_lossy().to_ascii_lowercase();
        if !seen_rel_paths.insert(dedup_key) {
            return Err(PackDownloadError::UnsafeArchiveEntry(format!(
                "duplicate archive entry: {raw_name}"
            )));
        }
        extracted_files += 1;
        if extracted_files > MAX_SPEC_FILES {
            return Err(PackDownloadError::TooManyFiles {
                limit: MAX_SPEC_FILES,
            });
        }

        let mut buf = Vec::new();
        entry
            .take(MAX_SINGLE_SPEC_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| PackDownloadError::Io(e.to_string()))?;

        let entry_len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        if entry_len > MAX_SINGLE_SPEC_BYTES {
            return Err(PackDownloadError::DecompressedTooLarge {
                limit: MAX_SINGLE_SPEC_BYTES,
            });
        }
        total_decompressed = total_decompressed.saturating_add(entry_len);
        if total_decompressed > max_decompressed_bytes {
            return Err(PackDownloadError::DecompressedTooLarge {
                limit: max_decompressed_bytes,
            });
        }

        let dest_path = staging_dir.join(&safe_rel);
        if let Some(parent) = dest_path.parent() {
            fs::create_dir_all(parent).map_err(|e| PackDownloadError::Io(e.to_string()))?;
        }
        let mut out = File::create(&dest_path).map_err(|e| PackDownloadError::Io(e.to_string()))?;
        out.write_all(&buf)
            .map_err(|e| PackDownloadError::Io(e.to_string()))?;
    }

    if extracted_files == 0 {
        return Err(PackDownloadError::InvalidArchive(
            "pack archive contains no .json completion specs".to_string(),
        ));
    }

    metadata.spec_count = extracted_files;
    let meta_bytes =
        serde_json::to_vec_pretty(&metadata).map_err(|e| PackDownloadError::Io(e.to_string()))?;
    let meta_path = staging_dir.join(PACK_META_FILENAME);
    fs::write(&meta_path, &meta_bytes).map_err(|e| PackDownloadError::Io(e.to_string()))?;

    // Atomic directory swap into `<completions_dir>/community/`.
    let community_dir = completions_dir.join(COMMUNITY_PACK_SUBDIR);
    let backup_dir = completions_dir.join(format!(".community-backup-{}", Uuid::new_v4()));
    let had_existing = community_dir.exists();
    if had_existing {
        fs::rename(&community_dir, &backup_dir)
            .map_err(|e| PackDownloadError::Io(format!("failed staging swap backup: {e}")))?;
    }

    match fs::rename(&staging_dir, &community_dir) {
        Ok(()) => {
            staging_guard.disarm();
            if had_existing {
                let _ = fs::remove_dir_all(&backup_dir);
            }
            Ok(PackInstallOutcome {
                metadata,
                community_dir,
            })
        }
        Err(err) => {
            if had_existing {
                let _ = fs::rename(&backup_dir, &community_dir);
            }
            Err(PackDownloadError::Io(format!(
                "failed to atomically install community spec pack: {err}"
            )))
        }
    }
}

/// Removes the installed `<completions_dir>/community/` spec pack atomically via temp rename.
pub fn remove_installed_community_pack(completions_dir: &Path) -> Result<bool, PackDownloadError> {
    let community_dir = completions_dir.join(COMMUNITY_PACK_SUBDIR);
    if !community_dir.exists() {
        return Ok(false);
    }
    let trash_dir = completions_dir.join(format!(".community-trash-{}", Uuid::new_v4()));
    fs::rename(&community_dir, &trash_dir).map_err(|e| PackDownloadError::Io(e.to_string()))?;
    let _ = fs::remove_dir_all(&trash_dir);
    Ok(true)
}

/// Reads installed community pack metadata from `<completions_dir>/community/.pack-meta.json`.
#[must_use]
pub fn read_installed_pack_meta(completions_dir: &Path) -> Option<InstalledCommunityPack> {
    let meta_path = completions_dir
        .join(COMMUNITY_PACK_SUBDIR)
        .join(PACK_META_FILENAME);
    let bytes = fs::read(meta_path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
