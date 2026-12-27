//! Pure-Rust external plugin installer & GitHub-hosted plugin index client backing Pawsh's
//! Preferences -> Plugins Browser.
//!
//! Security invariants:
//! - Pure-Rust `reqwest` (`rustls` + `ring`), HTTPS-only (loopback HTTP allowed only when
//!   explicitly enabled in tests), strict redirect validation (`Policy::none()` + hop check),
//!   10s connect/request timeout, bounded download size (`8 MiB` package / `2 MiB` index).
//! - Mandatory SHA-256 checksum verification when supplied by the index or caller.
//! - Optional Ed25519 signature verification (`ring::signature::ED25519`) rejecting tampered
//!   signatures before installation.
//! - Strict zip-slip / tar path-traversal & symlink-entry sanitization during archive extraction.
//! - Atomic directory install / update (`stage -> swap -> cleanup`).

use crate::api::RuntimeError;
use crate::capabilities_io::{
    MAX_NETWORK_REDIRECT_HOPS, MAX_NETWORK_RESPONSE_BYTES, NETWORK_IO_TIMEOUT,
    ensure_rustls_ring_provider, is_loopback_host,
};
use crate::loader::PLUGIN_MANIFEST_FILENAME;
use crate::manifest::{
    CURRENT_PAWSH_VERSION, ExternalPluginManifest, ExternalRuntimeKind, ValidatedExternalManifest,
};
use crate::permissions::{
    PLUGIN_SIGNATURE_FILENAME, PluginPermissionGrant, PluginPermissionStore, PluginSignatureSpec,
    SignatureStatus, TrustedKeyring, compute_plugin_signing_digest_for_manifest,
    load_detached_signature, verify_plugin_signature,
};
use flate2::read::GzDecoder;
use pawsh_core::PluginId;
use reqwest::Url;
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use zip::ZipArchive;

static STAGING_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Default configurable GitHub-hosted external plugin index JSON URL.
pub const DEFAULT_PLUGIN_INDEX_URL: &str =
    "https://raw.githubusercontent.com/laolarou726/Pawsh/main/plugins-index.json";

/// Maximum compressed plugin archive download size (`8 MiB`).
pub const MAX_PLUGIN_ARCHIVE_BYTES: usize = 8 * 1024 * 1024;
/// Maximum unpacked total size allowed for a plugin archive (`16 MiB`).
pub const MAX_PLUGIN_UNPACKED_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum number of files permitted inside a single plugin archive.
pub const MAX_PLUGIN_ARCHIVE_ENTRIES: usize = 256;

/// Root JSON document served by a GitHub-hosted external plugin catalog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginIndexDocument {
    #[serde(default = "default_index_schema")]
    pub schema_version: u32,
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub plugins: Vec<PluginIndexEntry>,
}

const fn default_index_schema() -> u32 {
    1
}

/// Single plugin entry advertised in a GitHub-hosted external plugin index JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginIndexEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default = "default_api_v2")]
    pub api_version: u32,
    #[serde(default)]
    pub min_pawsh_version: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub description_zh_cn: Option<String>,
    #[serde(default)]
    pub author: String,
    pub runtime: ExternalRuntimeKind,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    #[serde(default)]
    pub allowed_paths: Vec<String>,
    pub download_url: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub signature: Option<PluginSignatureSpec>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

const fn default_api_v2() -> u32 {
    2
}

/// Validated, extracted external plugin staged in a temporary directory awaiting explicit user
/// permission approval before atomic activation.
#[derive(Clone, Debug)]
pub struct StagedPluginPackage {
    pub manifest: ValidatedExternalManifest,
    pub signature_status: SignatureStatus,
    pub package_sha256: String,
    pub staged_dir: PathBuf,
    pub is_update: bool,
    pub existing_version: Option<String>,
}

impl StagedPluginPackage {
    /// Removes the temporary staging directory if it still exists (e.g. when user cancels).
    pub fn discard(&self) {
        let _ = std::fs::remove_dir_all(&self.staged_dir);
    }
}

fn validate_installer_url(raw_url: &str, allow_loopback_http: bool) -> Result<Url, RuntimeError> {
    if raw_url.trim().is_empty() || raw_url.chars().any(char::is_control) {
        return Err(RuntimeError::InvalidArgument(
            "URL must not be empty or contain control characters".to_string(),
        ));
    }
    let parsed = Url::parse(raw_url.trim())
        .map_err(|err| RuntimeError::InvalidArgument(format!("invalid URL '{raw_url}': {err}")))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(RuntimeError::InvalidArgument(
            "embedded URL credentials are forbidden".to_string(),
        ));
    }
    let Some(host) = parsed.host_str() else {
        return Err(RuntimeError::InvalidArgument(
            "URL missing host".to_string(),
        ));
    };
    match parsed.scheme() {
        "https" => Ok(parsed),
        "http" if allow_loopback_http && is_loopback_host(host) => Ok(parsed),
        other => Err(RuntimeError::InvalidArgument(format!(
            "scheme '{other}' is not allowed for plugin downloads (HTTPS required)"
        ))),
    }
}

async fn download_bounded_bytes(
    raw_url: &str,
    max_bytes: usize,
    allow_loopback_http: bool,
) -> Result<Vec<u8>, RuntimeError> {
    ensure_rustls_ring_provider();
    let mut current_url = validate_installer_url(raw_url, allow_loopback_http)?;

    let client = reqwest::Client::builder()
        .user_agent(format!("Pawsh/{CURRENT_PAWSH_VERSION}"))
        .connect_timeout(NETWORK_IO_TIMEOUT)
        .timeout(Duration::from_secs(30))
        .redirect(Policy::none())
        .build()
        .map_err(|err| RuntimeError::NetworkError(err.to_string()))?;

    for hop in 0..=MAX_NETWORK_REDIRECT_HOPS {
        let mut resp = client
            .get(current_url.clone())
            .send()
            .await
            .map_err(|err| RuntimeError::NetworkError(err.to_string()))?;

        let status = resp.status();
        if status.is_redirection() {
            if hop >= MAX_NETWORK_REDIRECT_HOPS {
                return Err(RuntimeError::NetworkError(format!(
                    "plugin download exceeded {MAX_NETWORK_REDIRECT_HOPS} redirects"
                )));
            }
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    RuntimeError::NetworkError("redirect missing valid Location header".to_string())
                })?;
            let next = current_url
                .join(loc)
                .map_err(|err| RuntimeError::NetworkError(format!("bad redirect URL: {err}")))?;
            current_url = validate_installer_url(next.as_str(), allow_loopback_http)?;
            continue;
        }

        if !status.is_success() {
            return Err(RuntimeError::NetworkError(format!(
                "HTTP {} downloading '{}'",
                status.as_u16(),
                current_url
            )));
        }
        if let Some(len) = resp.content_length()
            && len > max_bytes as u64
        {
            return Err(RuntimeError::ArchiveInvalid(format!(
                "download exceeds maximum allowed size ({max_bytes} bytes)"
            )));
        }

        let mut out = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|err| RuntimeError::NetworkError(err.to_string()))?
        {
            if out.len().saturating_add(chunk.len()) > max_bytes {
                return Err(RuntimeError::ArchiveInvalid(format!(
                    "download exceeded maximum allowed size ({max_bytes} bytes)"
                )));
            }
            out.extend_from_slice(&chunk);
        }
        return Ok(out);
    }

    Err(RuntimeError::NetworkError(
        "unexpected termination of plugin download redirect loop".to_string(),
    ))
}

use std::time::Duration;

/// Fetches and parses a GitHub-hosted external plugin catalog JSON off the UI thread.
pub async fn fetch_plugin_index(
    index_url: &str,
    allow_loopback_http: bool,
) -> Result<PluginIndexDocument, RuntimeError> {
    let bytes =
        download_bounded_bytes(index_url, MAX_NETWORK_RESPONSE_BYTES, allow_loopback_http).await?;
    let doc: PluginIndexDocument = serde_json::from_slice(&bytes).map_err(|err| {
        RuntimeError::InvalidArgument(format!("invalid plugin index JSON: {err}"))
    })?;
    if doc.schema_version != 1 {
        return Err(RuntimeError::InvalidArgument(format!(
            "unsupported plugin index schema_version {}",
            doc.schema_version
        )));
    }
    Ok(doc)
}

/// Downloads a plugin archive (`.zip` or `.tar.gz`/`.tgz`) from `url`, verifies optional SHA-256
/// and optional Ed25519 signature (including any index-declared `expected_signature`), extracts
/// safely into a staging directory, and validates `plugin.toml` (`api_version` & `min_pawsh_version`).
pub async fn stage_plugin_from_url(
    url: &str,
    expected_sha256: Option<&str>,
    expected_signature: Option<&PluginSignatureSpec>,
    external_plugins_root: &Path,
    keyring: &TrustedKeyring,
    allow_loopback_http: bool,
) -> Result<StagedPluginPackage, RuntimeError> {
    let bytes = download_bounded_bytes(url, MAX_PLUGIN_ARCHIVE_BYTES, allow_loopback_http).await?;
    let actual_sha = hex::encode(Sha256::digest(&bytes));
    if let Some(expected) = expected_sha256.map(str::trim).filter(|s| !s.is_empty())
        && !actual_sha.eq_ignore_ascii_case(expected)
    {
        return Err(RuntimeError::ArchiveInvalid(format!(
            "SHA-256 checksum mismatch (expected {expected}, got {actual_sha})"
        )));
    }

    let is_tgz =
        url.to_ascii_lowercase().ends_with(".tar.gz") || url.to_ascii_lowercase().ends_with(".tgz");
    let stage_dir = make_staging_dir("url")?;
    let extract_res = if is_tgz || bytes.starts_with(&[0x1F, 0x8B]) {
        extract_targz_safely(&bytes, &stage_dir)
    } else {
        extract_zip_safely(&bytes, &stage_dir)
    };
    if let Err(err) = extract_res {
        let _ = std::fs::remove_dir_all(&stage_dir);
        return Err(err);
    }

    finalize_staged_directory(
        stage_dir,
        actual_sha,
        expected_signature,
        external_plugins_root,
        keyring,
    )
}

/// Stages a local plugin archive (`.zip`, `.tar.gz`/`.tgz`) or plugin directory containing
/// `plugin.toml` into an isolated temporary staging directory for user review.
pub fn stage_plugin_from_local_path(
    source_path: &Path,
    external_plugins_root: &Path,
    keyring: &TrustedKeyring,
) -> Result<StagedPluginPackage, RuntimeError> {
    if !source_path.exists() {
        return Err(RuntimeError::ArchiveInvalid(format!(
            "local plugin path '{}' does not exist",
            source_path.display()
        )));
    }

    let stage_dir = make_staging_dir("local")?;
    let sha_hex = if source_path.is_dir() {
        if let Err(err) = copy_plugin_dir_safely(source_path, &stage_dir) {
            let _ = std::fs::remove_dir_all(&stage_dir);
            return Err(err);
        }
        hash_directory_contents(&stage_dir)?
    } else {
        let meta = std::fs::metadata(source_path).map_err(|source| RuntimeError::Io {
            path: source_path.to_path_buf(),
            source,
        })?;
        if meta.len() > MAX_PLUGIN_ARCHIVE_BYTES as u64 {
            let _ = std::fs::remove_dir_all(&stage_dir);
            return Err(RuntimeError::ArchiveInvalid(format!(
                "local archive exceeds maximum size ({MAX_PLUGIN_ARCHIVE_BYTES} bytes)"
            )));
        }
        let bytes = std::fs::read(source_path).map_err(|source| RuntimeError::Io {
            path: source_path.to_path_buf(),
            source,
        })?;
        let digest = hex::encode(Sha256::digest(&bytes));
        let lower = source_path.to_string_lossy().to_ascii_lowercase();
        let res = if lower.ends_with(".tar.gz")
            || source_path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tgz"))
            || bytes.starts_with(&[0x1F, 0x8B])
        {
            extract_targz_safely(&bytes, &stage_dir)
        } else if source_path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            || bytes.starts_with(b"PK\x03\x04")
        {
            extract_zip_safely(&bytes, &stage_dir)
        } else {
            Err(RuntimeError::ArchiveInvalid(
                "unsupported local plugin package (expected directory, .zip, or .tar.gz)"
                    .to_string(),
            ))
        };
        if let Err(err) = res {
            let _ = std::fs::remove_dir_all(&stage_dir);
            return Err(err);
        }
        digest
    };

    finalize_staged_directory(stage_dir, sha_hex, None, external_plugins_root, keyring)
}

/// Atomically installs or updates `staged` into `<external_plugins_root>/<sanitized_id>` and
/// persists the user-approved [`PluginPermissionGrant`].
pub fn commit_staged_plugin(
    staged: &StagedPluginPackage,
    external_plugins_root: &Path,
    config_dir: &Path,
    grant: PluginPermissionGrant,
) -> Result<PathBuf, RuntimeError> {
    if staged.signature_status.is_invalid() {
        return Err(RuntimeError::InvalidSignature(
            "cannot install plugin with an invalid Ed25519 signature".to_string(),
        ));
    }

    std::fs::create_dir_all(external_plugins_root).map_err(|source| RuntimeError::Io {
        path: external_plugins_root.to_path_buf(),
        source,
    })?;

    let target_dir =
        external_plugins_root.join(sanitize_plugin_dir_name(staged.manifest.id.as_str()));
    let backup_dir = external_plugins_root.join(format!(
        ".{}.bak-{}",
        sanitize_plugin_dir_name(staged.manifest.id.as_str()),
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&backup_dir);

    let had_existing = target_dir.exists();
    if had_existing {
        std::fs::rename(&target_dir, &backup_dir).map_err(|source| RuntimeError::Io {
            path: target_dir.clone(),
            source,
        })?;
    }

    // Move staged dir into place; fall back to recursive copy if crossing filesystem boundaries.
    let install_res = if std::fs::rename(&staged.staged_dir, &target_dir).is_ok() {
        Ok(())
    } else {
        copy_plugin_dir_safely(&staged.staged_dir, &target_dir).map(|()| {
            let _ = std::fs::remove_dir_all(&staged.staged_dir);
        })
    };

    if let Err(err) = install_res {
        let _ = std::fs::remove_dir_all(&target_dir);
        if had_existing {
            let _ = std::fs::rename(&backup_dir, &target_dir);
        }
        return Err(err);
    }

    if had_existing {
        let _ = std::fs::remove_dir_all(&backup_dir);
    }

    // Persist user-approved capabilities & scoped allow-lists atomically.
    let perm_path = PluginPermissionStore::path_for_config_dir(config_dir);
    let mut store = PluginPermissionStore::load_from_path(&perm_path);
    store.upsert(grant);
    store.save_to_path(&perm_path)?;

    Ok(target_dir)
}

/// Removes an installed external plugin directory and deletes its persisted permission grant.
pub fn uninstall_external_plugin(
    plugin_id: &PluginId,
    plugin_dir: &Path,
    external_plugins_root: &Path,
    config_dir: &Path,
) -> Result<(), RuntimeError> {
    let canon_root =
        std::fs::canonicalize(external_plugins_root).map_err(|source| RuntimeError::Io {
            path: external_plugins_root.to_path_buf(),
            source,
        })?;
    let canon_target = std::fs::canonicalize(plugin_dir).map_err(|source| RuntimeError::Io {
        path: plugin_dir.to_path_buf(),
        source,
    })?;
    if !canon_target.starts_with(&canon_root) || canon_target == canon_root {
        return Err(RuntimeError::ArchiveInvalid(
            "refusing to uninstall directory outside external plugins root".to_string(),
        ));
    }
    std::fs::remove_dir_all(&canon_target).map_err(|source| RuntimeError::Io {
        path: canon_target,
        source,
    })?;

    let perm_path = PluginPermissionStore::path_for_config_dir(config_dir);
    let mut store = PluginPermissionStore::load_from_path(&perm_path);
    if store.remove(plugin_id).is_some() {
        store.save_to_path(&perm_path)?;
    }
    Ok(())
}

fn sanitize_plugin_dir_name(plugin_id: &str) -> String {
    plugin_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn make_staging_dir(label: &str) -> Result<PathBuf, RuntimeError> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = STAGING_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "pawsh-plugin-stage-{label}-{}-{stamp}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|source| RuntimeError::Io {
        path: dir.clone(),
        source,
    })?;
    Ok(dir)
}

fn locate_plugin_root(stage_dir: &Path) -> Result<PathBuf, RuntimeError> {
    if stage_dir.join(PLUGIN_MANIFEST_FILENAME).is_file() {
        return Ok(stage_dir.to_path_buf());
    }
    // Common archive pattern: single top-level directory containing `plugin.toml`.
    let mut child_dirs = Vec::new();
    if let Ok(rd) = std::fs::read_dir(stage_dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() && p.join(PLUGIN_MANIFEST_FILENAME).is_file() {
                child_dirs.push(p);
            }
        }
    }
    if child_dirs.len() == 1 {
        return Ok(child_dirs.remove(0));
    }
    Err(RuntimeError::ArchiveInvalid(
        "plugin package must contain 'plugin.toml' at root or in a single top-level folder"
            .to_string(),
    ))
}

fn finalize_staged_directory(
    stage_dir: PathBuf,
    package_sha256: String,
    index_signature: Option<&PluginSignatureSpec>,
    external_plugins_root: &Path,
    keyring: &TrustedKeyring,
) -> Result<StagedPluginPackage, RuntimeError> {
    let plugin_root = match locate_plugin_root(&stage_dir) {
        Ok(root) => root,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&stage_dir);
            return Err(err);
        }
    };

    // Flatten single nested folder into `stage_dir` if needed so `stage_dir` is directly movable.
    let final_stage = if plugin_root == stage_dir {
        stage_dir
    } else {
        let flat_dir = make_staging_dir("flat")?;
        if let Err(err) = copy_plugin_dir_safely(&plugin_root, &flat_dir) {
            let _ = std::fs::remove_dir_all(&stage_dir);
            let _ = std::fs::remove_dir_all(&flat_dir);
            return Err(err);
        }
        let _ = std::fs::remove_dir_all(&stage_dir);
        flat_dir
    };

    let manifest_path = final_stage.join(PLUGIN_MANIFEST_FILENAME);
    let raw_manifest = match ExternalPluginManifest::load_from_path(&manifest_path) {
        Ok(m) => m,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&final_stage);
            return Err(err);
        }
    };
    let manifest = match raw_manifest.validate() {
        Ok(v) => v,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&final_stage);
            return Err(err);
        }
    };

    let entry_path = final_stage.join(&manifest.entry_relative);
    let entry_bytes = match std::fs::read(&entry_path) {
        Ok(b) => b,
        Err(source) => {
            let _ = std::fs::remove_dir_all(&final_stage);
            return Err(RuntimeError::Io {
                path: entry_path,
                source,
            });
        }
    };

    let detached_sig = load_detached_signature(&final_stage)?;
    let embedded_sig = detached_sig.as_ref().or(manifest.signature.as_ref());
    let digest = compute_plugin_signing_digest_for_manifest(&manifest, &entry_bytes);
    let signature_status = match (embedded_sig, index_signature) {
        (Some(emb), Some(idx)) => {
            let emb_status = verify_plugin_signature(&digest, Some(emb), keyring);
            let idx_status = verify_plugin_signature(&digest, Some(idx), keyring);
            if emb_status.is_invalid() {
                emb_status
            } else if idx_status.is_invalid() {
                idx_status
            } else if emb.signature.trim() != idx.signature.trim() {
                SignatureStatus::Invalid {
                    reason: "catalog signature does not match package signature".to_string(),
                }
            } else {
                emb_status
            }
        }
        (Some(emb), None) => verify_plugin_signature(&digest, Some(emb), keyring),
        (None, Some(idx)) => {
            let idx_status = verify_plugin_signature(&digest, Some(idx), keyring);
            if idx_status.is_verified()
                && let Ok(sig_toml) = toml::to_string_pretty(idx)
            {
                let sig_path = final_stage.join(PLUGIN_SIGNATURE_FILENAME);
                let _ = pawsh_core::fs::atomic_write(&sig_path, sig_toml.as_bytes());
            }
            idx_status
        }
        (None, None) => SignatureStatus::Unsigned,
    };

    // Check whether this plugin ID is already installed (Update vs fresh Install).
    let existing_dir = external_plugins_root.join(sanitize_plugin_dir_name(manifest.id.as_str()));
    let existing_version = if existing_dir.join(PLUGIN_MANIFEST_FILENAME).is_file() {
        ExternalPluginManifest::load_from_path(&existing_dir.join(PLUGIN_MANIFEST_FILENAME))
            .ok()
            .map(|m| m.version)
    } else {
        None
    };

    Ok(StagedPluginPackage {
        manifest,
        signature_status,
        package_sha256,
        staged_dir: final_stage,
        is_update: existing_version.is_some(),
        existing_version,
    })
}

fn sanitize_archive_rel_path(raw: &Path) -> Result<PathBuf, RuntimeError> {
    if raw.is_absolute() {
        return Err(RuntimeError::ArchiveInvalid(format!(
            "archive entry '{}' has forbidden absolute path",
            raw.display()
        )));
    }
    let mut clean = PathBuf::new();
    for comp in raw.components() {
        match comp {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.contains('\0') || s.contains('\\') {
                    return Err(RuntimeError::ArchiveInvalid(format!(
                        "archive entry '{}' contains forbidden characters",
                        raw.display()
                    )));
                }
                clean.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(RuntimeError::ArchiveInvalid(format!(
                    "archive entry '{}' attempts path traversal (zip-slip)",
                    raw.display()
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(RuntimeError::ArchiveInvalid(
            "archive contains empty entry path".to_string(),
        ));
    }
    Ok(clean)
}

fn extract_zip_safely(bytes: &[u8], dest_dir: &Path) -> Result<(), RuntimeError> {
    let cursor = std::io::Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor)
        .map_err(|err| RuntimeError::ArchiveInvalid(format!("invalid zip archive: {err}")))?;
    if archive.len() > MAX_PLUGIN_ARCHIVE_ENTRIES {
        return Err(RuntimeError::ArchiveInvalid(format!(
            "zip archive exceeds maximum of {MAX_PLUGIN_ARCHIVE_ENTRIES} entries"
        )));
    }

    let mut total_unpacked = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|err| RuntimeError::ArchiveInvalid(format!("zip entry error: {err}")))?;
        let raw_name = entry
            .name()
            .map_err(|err| RuntimeError::ArchiveInvalid(format!("invalid zip entry name: {err}")))?
            .into_owned();
        if raw_name.ends_with('/') {
            continue;
        }
        if entry.is_symlink() {
            return Err(RuntimeError::ArchiveInvalid(format!(
                "zip archive contains forbidden symlink entry '{raw_name}'"
            )));
        }
        let rel = sanitize_archive_rel_path(Path::new(&raw_name))?;
        let out_path = dest_dir.join(&rel);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| RuntimeError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let mut buf = Vec::new();
        let remaining = MAX_PLUGIN_UNPACKED_BYTES.saturating_sub(total_unpacked);
        (&mut entry)
            .take(remaining + 1)
            .read_to_end(&mut buf)
            .map_err(|err| RuntimeError::ArchiveInvalid(format!("zip read error: {err}")))?;
        total_unpacked = total_unpacked.saturating_add(buf.len() as u64);
        if total_unpacked > MAX_PLUGIN_UNPACKED_BYTES {
            return Err(RuntimeError::ArchiveInvalid(format!(
                "zip archive exceeds unpacked size cap ({MAX_PLUGIN_UNPACKED_BYTES} bytes)"
            )));
        }
        std::fs::write(&out_path, &buf).map_err(|source| RuntimeError::Io {
            path: out_path,
            source,
        })?;
    }
    Ok(())
}

fn extract_targz_safely(bytes: &[u8], dest_dir: &Path) -> Result<(), RuntimeError> {
    let gz = GzDecoder::new(std::io::Cursor::new(bytes));
    let mut archive = tar::Archive::new(gz);
    let entries = archive
        .entries()
        .map_err(|err| RuntimeError::ArchiveInvalid(format!("invalid tar.gz archive: {err}")))?;

    let mut entry_count = 0usize;
    let mut total_unpacked = 0u64;
    for raw_entry in entries {
        let mut entry = raw_entry
            .map_err(|err| RuntimeError::ArchiveInvalid(format!("tar entry error: {err}")))?;
        entry_count += 1;
        if entry_count > MAX_PLUGIN_ARCHIVE_ENTRIES {
            return Err(RuntimeError::ArchiveInvalid(format!(
                "tar.gz archive exceeds maximum of {MAX_PLUGIN_ARCHIVE_ENTRIES} entries"
            )));
        }
        let entry_type = entry.header().entry_type();
        if entry_type.is_dir() {
            continue;
        }
        if entry_type.is_symlink() || entry_type.is_hard_link() || !entry_type.is_file() {
            return Err(RuntimeError::ArchiveInvalid(
                "tar.gz archive contains forbidden symlink, hardlink, or non-regular entry"
                    .to_string(),
            ));
        }
        let entry_path = entry
            .path()
            .map_err(|err| RuntimeError::ArchiveInvalid(format!("tar path error: {err}")))?
            .into_owned();
        let rel = sanitize_archive_rel_path(&entry_path)?;
        let out_path = dest_dir.join(&rel);
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| RuntimeError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let mut buf = Vec::new();
        let remaining = MAX_PLUGIN_UNPACKED_BYTES.saturating_sub(total_unpacked);
        (&mut entry)
            .take(remaining + 1)
            .read_to_end(&mut buf)
            .map_err(|err| RuntimeError::ArchiveInvalid(format!("tar read error: {err}")))?;
        total_unpacked = total_unpacked.saturating_add(buf.len() as u64);
        if total_unpacked > MAX_PLUGIN_UNPACKED_BYTES {
            return Err(RuntimeError::ArchiveInvalid(format!(
                "tar.gz archive exceeds unpacked size cap ({MAX_PLUGIN_UNPACKED_BYTES} bytes)"
            )));
        }
        std::fs::write(&out_path, &buf).map_err(|source| RuntimeError::Io {
            path: out_path,
            source,
        })?;
    }
    Ok(())
}

fn copy_plugin_dir_safely(src: &Path, dst: &Path) -> Result<(), RuntimeError> {
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    copy_dir_recursive(src, dst, &mut count, &mut total_bytes)
}

fn copy_dir_recursive(
    src: &Path,
    dst: &Path,
    count: &mut usize,
    total_bytes: &mut u64,
) -> Result<(), RuntimeError> {
    std::fs::create_dir_all(dst).map_err(|source| RuntimeError::Io {
        path: dst.to_path_buf(),
        source,
    })?;
    let rd = std::fs::read_dir(src).map_err(|source| RuntimeError::Io {
        path: src.to_path_buf(),
        source,
    })?;
    for entry in rd {
        let entry = entry.map_err(|source| RuntimeError::Io {
            path: src.to_path_buf(),
            source,
        })?;
        let file_type = entry.file_type().map_err(|source| RuntimeError::Io {
            path: entry.path(),
            source,
        })?;
        if file_type.is_symlink() {
            return Err(RuntimeError::ArchiveInvalid(format!(
                "plugin directory contains forbidden symlink '{}'",
                entry.path().display()
            )));
        }
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&entry.path(), &target, count, total_bytes)?;
        } else if file_type.is_file() {
            *count += 1;
            if *count > MAX_PLUGIN_ARCHIVE_ENTRIES {
                return Err(RuntimeError::ArchiveInvalid(format!(
                    "plugin directory exceeds maximum of {MAX_PLUGIN_ARCHIVE_ENTRIES} files"
                )));
            }
            let src_path = entry.path();
            let file = std::fs::File::open(&src_path).map_err(|source| RuntimeError::Io {
                path: src_path.clone(),
                source,
            })?;
            let meta = file.metadata().map_err(|source| RuntimeError::Io {
                path: src_path.clone(),
                source,
            })?;
            let remaining = MAX_PLUGIN_UNPACKED_BYTES.saturating_sub(*total_bytes);
            if meta.len() > remaining {
                return Err(RuntimeError::ArchiveInvalid(format!(
                    "plugin directory exceeds size limit ({MAX_PLUGIN_UNPACKED_BYTES} bytes)"
                )));
            }

            let mut limited = file.take(remaining.saturating_add(1));
            let mut out_file =
                std::fs::File::create(&target).map_err(|source| RuntimeError::Io {
                    path: target.clone(),
                    source,
                })?;
            let mut buf = vec![0u8; 64 * 1024];
            let mut copied = 0u64;
            loop {
                let n = limited.read(&mut buf).map_err(|source| RuntimeError::Io {
                    path: src_path.clone(),
                    source,
                })?;
                if n == 0 {
                    break;
                }
                copied = copied.saturating_add(n as u64);
                if copied > remaining {
                    let _ = std::fs::remove_file(&target);
                    return Err(RuntimeError::ArchiveInvalid(format!(
                        "plugin directory exceeds size limit ({MAX_PLUGIN_UNPACKED_BYTES} bytes)"
                    )));
                }
                out_file
                    .write_all(&buf[..n])
                    .map_err(|source| RuntimeError::Io {
                        path: target.clone(),
                        source,
                    })?;
            }
            *total_bytes = total_bytes.saturating_add(copied);
        }
    }
    Ok(())
}

fn hash_directory_contents(dir: &Path) -> Result<String, RuntimeError> {
    let mut files = Vec::new();
    collect_files_sorted(dir, dir, &mut files)?;
    files.sort();
    let mut hasher = Sha256::new();
    for rel in files {
        hasher.update(rel.to_string_lossy().as_bytes());
        hasher.update(b"\0");
        let data = std::fs::read(dir.join(&rel)).map_err(|source| RuntimeError::Io {
            path: dir.join(&rel),
            source,
        })?;
        hasher.update((data.len() as u64).to_le_bytes());
        hasher.update(&data);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn collect_files_sorted(
    root: &Path,
    cur: &Path,
    out: &mut Vec<PathBuf>,
) -> Result<(), RuntimeError> {
    let rd = std::fs::read_dir(cur).map_err(|source| RuntimeError::Io {
        path: cur.to_path_buf(),
        source,
    })?;
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files_sorted(root, &path, out)?;
        } else if path.is_file()
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push(rel.to_path_buf());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::{
        ExternalCapabilities, PluginSigningInput, compute_plugin_signing_digest,
        sign_plugin_digest_with_seed,
    };
    use std::io::Write;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use zip::write::SimpleFileOptions;

    fn build_zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = SimpleFileOptions::default();
            for (name, data) in files {
                zw.start_file(*name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn zip_slip_archive_is_strictly_rejected() {
        let evil_zip = build_zip_bytes(&[
            ("../escape.txt", b"pwned"),
            (
                "plugin.toml",
                b"id='a'\nname='a'\nversion='1.0.0'\nentry='init.lua'\n",
            ),
        ]);
        let stage = make_staging_dir("zipslip-test").unwrap();
        let res = extract_zip_safely(&evil_zip, &stage);
        assert!(matches!(res, Err(RuntimeError::ArchiveInvalid(_))));
        let _ = std::fs::remove_dir_all(&stage);
    }

    #[tokio::test]
    async fn mock_http_plugin_browser_index_install_update_and_uninstall_roundtrip() {
        let seed = [0x77u8; 32];
        let v1_lua = br#"pawsh.register_command({ id = "ext.idx.hi", title = "Hi V1" })"#;
        let v2_lua = br#"pawsh.register_command({ id = "ext.idx.hi", title = "Hi V2" })"#;

        let d1 = compute_plugin_signing_digest(&PluginSigningInput {
            plugin_id: "com.example.idx",
            version: "1.0.0",
            api_version: 2,
            min_pawsh_version: Some("1.10.0"),
            entry_rel: "init.lua",
            capabilities: ExternalCapabilities::COMMAND_PALETTE,
            allowed_domains: &[],
            allowed_paths: &[],
            entry_bytes: v1_lua,
        });
        let (pub_hex, sig1) = sign_plugin_digest_with_seed(&seed, &d1).unwrap();
        let d2 = compute_plugin_signing_digest(&PluginSigningInput {
            plugin_id: "com.example.idx",
            version: "1.1.0",
            api_version: 2,
            min_pawsh_version: Some("1.10.0"),
            entry_rel: "init.lua",
            capabilities: ExternalCapabilities::COMMAND_PALETTE,
            allowed_domains: &[],
            allowed_paths: &[],
            entry_bytes: v2_lua,
        });
        let (_, sig2) = sign_plugin_digest_with_seed(&seed, &d2).unwrap();

        let manifest_v1 = format!(
            "id = \"com.example.idx\"\nname = \"Index Demo\"\nversion = \"1.0.0\"\napi_version = 2\nmin_pawsh_version = \"1.10.0\"\nentry = \"init.lua\"\ncapabilities = [\"COMMAND_PALETTE\"]\n[signature]\nkey_id = \"official\"\npublic_key_hex = \"{pub_hex}\"\nsignature = \"{sig1}\"\n"
        );
        let manifest_v2 = format!(
            "id = \"com.example.idx\"\nname = \"Index Demo\"\nversion = \"1.1.0\"\napi_version = 2\nmin_pawsh_version = \"1.10.0\"\nentry = \"init.lua\"\ncapabilities = [\"COMMAND_PALETTE\"]\n[signature]\nkey_id = \"official\"\npublic_key_hex = \"{pub_hex}\"\nsignature = \"{sig2}\"\n"
        );

        let zip_v1 = build_zip_bytes(&[
            ("plugin.toml", manifest_v1.as_bytes()),
            ("init.lua", v1_lua),
        ]);
        let zip_v2 = build_zip_bytes(&[
            ("plugin.toml", manifest_v2.as_bytes()),
            ("init.lua", v2_lua),
        ]);
        let sha_v1 = hex::encode(Sha256::digest(&zip_v1));
        let sha_v2 = hex::encode(Sha256::digest(&zip_v2));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let index_json = serde_json::json!({
            "schema_version": 1,
            "generated_at": "2026-12-27T00:00:00Z",
            "plugins": [{
                "id": "com.example.idx",
                "name": "Index Demo",
                "version": "1.0.0",
                "api_version": 2,
                "min_pawsh_version": "1.10.0",
                "description": "Mock index plugin",
                "description_zh_cn": "模拟索引插件",
                "author": "Pawsh",
                "runtime": "lua",
                "capabilities": ["COMMAND_PALETTE"],
                "download_url": format!("http://{addr}/v1.zip"),
                "sha256": sha_v1,
            }]
        })
        .to_string();

        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req = [0u8; 1024];
                let n = sock.read(&mut req).await.unwrap();
                let req_str = String::from_utf8_lossy(&req[..n]);
                let (ctype, body): (&str, Vec<u8>) = if req_str.starts_with("GET /index.json ") {
                    ("application/json", index_json.as_bytes().to_vec())
                } else if req_str.starts_with("GET /v1.zip ") {
                    ("application/zip", zip_v1.clone())
                } else {
                    ("application/zip", zip_v2.clone())
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                sock.write_all(hdr.as_bytes()).await.unwrap();
                sock.write_all(&body).await.unwrap();
            }
        });

        let cfg_root = make_staging_dir("cfg-root").unwrap();
        let ext_root = cfg_root.join("plugins").join("external");
        let mut keyring = TrustedKeyring::new();
        keyring.add_key_hex("official", &pub_hex).unwrap();

        // 1. Fetch index JSON
        let doc = fetch_plugin_index(&format!("http://{addr}/index.json"), true)
            .await
            .unwrap();
        assert_eq!(doc.plugins.len(), 1);
        let entry = &doc.plugins[0];

        // 2. Stage & verify Ed25519 signature + install v1.0.0
        let staged_v1 = stage_plugin_from_url(
            &entry.download_url,
            entry.sha256.as_deref(),
            entry.signature.as_ref(),
            &ext_root,
            &keyring,
            true,
        )
        .await
        .unwrap();
        assert!(!staged_v1.is_update);
        assert!(staged_v1.signature_status.is_verified());

        let grant1 = PluginPermissionGrant::allow_all(
            &staged_v1.manifest.id,
            staged_v1.manifest.external_capabilities,
            staged_v1.manifest.allowed_domains.clone(),
            staged_v1.manifest.allowed_paths.clone(),
            staged_v1.signature_status.clone(),
        );
        let installed_dir = commit_staged_plugin(&staged_v1, &ext_root, &cfg_root, grant1).unwrap();
        assert!(installed_dir.join("plugin.toml").is_file());

        // 3. Stage & commit update v1.1.0
        let staged_v2 = stage_plugin_from_url(
            &format!("http://{addr}/v2.zip"),
            Some(&sha_v2),
            None,
            &ext_root,
            &keyring,
            true,
        )
        .await
        .unwrap();
        assert!(staged_v2.is_update);
        assert_eq!(staged_v2.existing_version.as_deref(), Some("1.0.0"));
        let grant2 = PluginPermissionGrant::allow_all(
            &staged_v2.manifest.id,
            staged_v2.manifest.external_capabilities,
            Vec::new(),
            Vec::new(),
            staged_v2.signature_status.clone(),
        );
        let updated_dir = commit_staged_plugin(&staged_v2, &ext_root, &cfg_root, grant2).unwrap();
        let updated_toml = std::fs::read_to_string(updated_dir.join("plugin.toml")).unwrap();
        assert!(updated_toml.contains("1.1.0"));

        // 4. Uninstall cleans directory & permission store
        uninstall_external_plugin(&staged_v2.manifest.id, &updated_dir, &ext_root, &cfg_root)
            .unwrap();
        assert!(!updated_dir.exists());

        server.await.unwrap();
        let _ = std::fs::remove_dir_all(&cfg_root);
    }

    #[tokio::test]
    async fn stage_from_url_verifies_index_signature_and_rejects_spoofed_index_signature() {
        let seed = [0x91u8; 32];
        let lua_src = br#"pawsh.register_command({ id = "ext.idxsig.hi", title = "IdxSig" })"#;
        let digest = compute_plugin_signing_digest(&PluginSigningInput {
            plugin_id: "com.example.idxsig",
            version: "1.0.0",
            api_version: 2,
            min_pawsh_version: Some("1.10.0"),
            entry_rel: "init.lua",
            capabilities: ExternalCapabilities::COMMAND_PALETTE,
            allowed_domains: &[],
            allowed_paths: &[],
            entry_bytes: lua_src,
        });
        let (pub_hex, valid_sig_hex) = sign_plugin_digest_with_seed(&seed, &digest).unwrap();

        // Unsigned archive: relies solely on catalog/index signature!
        let unsigned_manifest = "id = \"com.example.idxsig\"\nname = \"IdxSig\"\nversion = \"1.0.0\"\napi_version = 2\nmin_pawsh_version = \"1.10.0\"\nentry = \"init.lua\"\ncapabilities = [\"COMMAND_PALETTE\"]\n";
        let zip_bytes = build_zip_bytes(&[
            ("plugin.toml", unsigned_manifest.as_bytes()),
            ("init.lua", lua_src),
        ]);
        let sha_hex = hex::encode(Sha256::digest(&zip_bytes));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let zc = zip_bytes.clone();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req = [0u8; 512];
                let _ = sock.read(&mut req).await.unwrap();
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    zc.len()
                );
                sock.write_all(hdr.as_bytes()).await.unwrap();
                sock.write_all(&zc).await.unwrap();
            }
        });

        let cfg_root = make_staging_dir("idxsig-cfg").unwrap();
        let ext_root = cfg_root.join("plugins").join("external");
        let mut keyring = TrustedKeyring::new();
        keyring.add_key_hex("official", &pub_hex).unwrap();

        // 1. Valid index signature verifies and writes detached `plugin.sig` into staged dir
        let valid_spec = PluginSignatureSpec {
            key_id: Some("official".to_string()),
            public_key_hex: Some(pub_hex.clone()),
            signature: valid_sig_hex.clone(),
        };
        let staged_ok = stage_plugin_from_url(
            &format!("http://{addr}/pkg.zip"),
            Some(&sha_hex),
            Some(&valid_spec),
            &ext_root,
            &keyring,
            true,
        )
        .await
        .unwrap();
        assert!(staged_ok.signature_status.is_verified());
        assert!(
            staged_ok
                .staged_dir
                .join(PLUGIN_SIGNATURE_FILENAME)
                .is_file()
        );
        staged_ok.discard();

        // 2. Spoofed / tampered index signature produces `Invalid` and blocks commit!
        let mut bad_sig = valid_sig_hex;
        bad_sig.replace_range(
            0..2,
            if bad_sig.starts_with("00") {
                "ff"
            } else {
                "00"
            },
        );
        let spoofed_spec = PluginSignatureSpec {
            key_id: Some("official".to_string()),
            public_key_hex: Some(pub_hex),
            signature: bad_sig,
        };
        let staged_bad = stage_plugin_from_url(
            &format!("http://{addr}/pkg.zip"),
            Some(&sha_hex),
            Some(&spoofed_spec),
            &ext_root,
            &keyring,
            true,
        )
        .await
        .unwrap();
        assert!(staged_bad.signature_status.is_invalid());
        let grant = PluginPermissionGrant::allow_all(
            &staged_bad.manifest.id,
            staged_bad.manifest.external_capabilities,
            Vec::new(),
            Vec::new(),
            staged_bad.signature_status.clone(),
        );
        let commit_err =
            commit_staged_plugin(&staged_bad, &ext_root, &cfg_root, grant).unwrap_err();
        assert!(matches!(commit_err, RuntimeError::InvalidSignature(_)));
        staged_bad.discard();

        server.await.unwrap();
        let _ = std::fs::remove_dir_all(&cfg_root);
    }
}
