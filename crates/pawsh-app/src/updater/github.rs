//! GitHub Releases client, manifest parser, SemVer comparison, and URL trust validation.

use pawsh_config::UpdateChannel;
use pawsh_core::Locale;
use reqwest::header::{ACCEPT, HeaderMap, RETRY_AFTER};
use reqwest::redirect::Policy;
use reqwest::{Client, StatusCode, Url};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Once;
use std::time::Duration;
use thiserror::Error;

/// Canonical GitHub `owner/repo` hosting official Pawsh releases.
pub const DEFAULT_GITHUB_REPO: &str = "laolarou726/Pawsh";

/// Current compiled Pawsh crate version (`Cargo.toml` `[workspace.package].version`).
pub const CURRENT_APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Hard upper bound on downloaded release artifacts (256 MiB).
pub const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;

const DEFAULT_TIMEOUT_SECS: u64 = 20;
const CONNECT_TIMEOUT_SECS: u64 = 15;
const NOTES_TIMEOUT_SECS: u64 = 6;
const MAX_REDIRECTS: usize = 10;

static RUSTLS_PROVIDER_INIT: Once = Once::new();

/// Errors produced while checking, downloading, verifying, or applying Pawsh updates.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum UpdateError {
    #[error("network error: {0}")]
    Network(String),
    #[error("GitHub API rate limit reached")]
    RateLimited { reset_epoch: Option<u64> },
    #[error("invalid update response: {0}")]
    InvalidResponse(String),
    #[error("no releases found")]
    NoReleasesFound,
    #[error("invalid semantic version: {0}")]
    InvalidVersion(String),
    #[error("untrusted update URL: {0}")]
    UntrustedUrl(String),
    #[error("no compatible release package found for this platform")]
    AssetNotFound,
    #[error("release package is missing its required SHA-256 checksum")]
    ChecksumMissing,
    #[error("SHA-256 checksum mismatch (expected {expected}, got {actual})")]
    ChecksumMismatch { expected: String, actual: String },
    #[error("downloaded size mismatch (expected {expected} bytes, got {actual} bytes)")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("download exceeded maximum allowed size ({limit} bytes)")]
    DownloadTooLarge { limit: u64 },
    #[error("download cancelled")]
    Cancelled,
    #[error("I/O error: {0}")]
    Io(String),
    #[error("failed to install update: {0}")]
    Install(String),
    #[error("auto-updater is disabled on this platform")]
    Disabled,
}

/// Configured GitHub Releases endpoint (supports optional mirror or localhost test servers).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateEndpoint {
    pub repo: String,
    pub web_base_url: String,
    pub api_base_url: String,
    pub allowed_custom_host: Option<String>,
}

impl UpdateEndpoint {
    /// Returns the default official GitHub endpoint, honoring optional `PAWSH_UPDATE_ENDPOINT`.
    pub fn default_github() -> Self {
        if let Ok(raw) = std::env::var("PAWSH_UPDATE_ENDPOINT") {
            let trimmed = raw.trim().trim_end_matches('/');
            if !trimmed.is_empty()
                && let Ok(parsed) = Url::parse(trimmed)
                && let Some(host) = parsed.host_str().map(str::to_ascii_lowercase)
            {
                let scheme = parsed.scheme();
                let is_local_http = scheme == "http" && is_loopback_host(&host);
                if scheme == "https" || is_local_http {
                    return Self {
                        repo: DEFAULT_GITHUB_REPO.to_string(),
                        web_base_url: trimmed.to_string(),
                        api_base_url: trimmed.to_string(),
                        allowed_custom_host: Some(host),
                    };
                }
            }
        }
        Self {
            repo: DEFAULT_GITHUB_REPO.to_string(),
            web_base_url: format!("https://github.com/{DEFAULT_GITHUB_REPO}"),
            api_base_url: format!("https://api.github.com/repos/{DEFAULT_GITHUB_REPO}"),
            allowed_custom_host: None,
        }
    }

    /// Creates an endpoint pointing at a local HTTP server (for deterministic offline tests).
    #[cfg(test)]
    pub fn for_local_server(base_url: impl Into<String>) -> Self {
        let base = base_url.into().trim_end_matches('/').to_string();
        let host = Url::parse(&base)
            .ok()
            .and_then(|u| u.host_str().map(str::to_ascii_lowercase));
        Self {
            repo: DEFAULT_GITHUB_REPO.to_string(),
            web_base_url: base.clone(),
            api_base_url: base,
            allowed_custom_host: host,
        }
    }

    /// Human-browsable GitHub Releases page URL.
    pub fn releases_page_url(&self) -> String {
        format!("{}/releases", self.web_base_url.trim_end_matches('/'))
    }
}

/// Single downloadable release artifact matching Pawsh's 14-asset matrix contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub os: String,
    pub arch: String,
    pub target: String,
    pub format: String,
    pub filename: String,
    pub primary: bool,
    pub size: u64,
    pub sha256: Option<String>,
    pub url: String,
}

/// Normalized metadata for a published Pawsh release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub prerelease: bool,
    pub published_at: String,
    pub release_url: String,
    pub checksums_url: Option<String>,
    pub notes: Option<String>,
    pub notes_zh_cn: Option<String>,
    pub assets: Vec<ReleaseAsset>,
}

impl ReleaseInfo {
    /// Returns localized release notes for `locale`, falling back to English when unavailable.
    #[inline]
    pub fn localized_notes(&self, locale: Locale) -> Option<&str> {
        match locale {
            Locale::ZhCn => self
                .notes_zh_cn
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| self.notes.as_deref().filter(|s| !s.trim().is_empty())),
            Locale::En => self
                .notes
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| self.notes_zh_cn.as_deref().filter(|s| !s.trim().is_empty())),
        }
    }
}

/// Installs `rustls`'s pure-Rust `ring` crypto provider once before building any `reqwest` client.
#[allow(deprecated)] // Intentional: avoids aws-lc-sys/CMake/NASM across all 6 CI targets
pub fn ensure_rustls_ring_provider() {
    RUSTLS_PROVIDER_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[inline]
fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]")
}

fn is_trusted_github_host(host: &str) -> bool {
    host == "github.com"
        || host == "api.github.com"
        || host.ends_with(".github.com")
        || host.ends_with(".githubusercontent.com")
}

/// Validates that an update manifest or download URL uses HTTPS on a trusted host
/// (or loopback HTTP strictly when `allowed_custom_host` matches that loopback host in tests).
pub fn validate_download_url(
    raw_url: &str,
    allowed_custom_host: Option<&str>,
) -> Result<(), UpdateError> {
    if raw_url.chars().any(char::is_control) {
        return Err(UpdateError::UntrustedUrl(raw_url.to_string()));
    }
    let parsed = Url::parse(raw_url).map_err(|_| UpdateError::UntrustedUrl(raw_url.to_string()))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(UpdateError::UntrustedUrl(raw_url.to_string()));
    }
    let Some(raw_host) = parsed.host_str() else {
        return Err(UpdateError::UntrustedUrl(raw_url.to_string()));
    };
    let host = raw_host.to_ascii_lowercase();
    let custom_match = allowed_custom_host
        .map(str::to_ascii_lowercase)
        .is_some_and(|allowed| allowed == host);

    match parsed.scheme() {
        "https" if is_trusted_github_host(&host) || custom_match => Ok(()),
        "http" if is_loopback_host(&host) && custom_match => Ok(()),
        _ => Err(UpdateError::UntrustedUrl(raw_url.to_string())),
    }
}

/// Builds a reusable `reqwest::Client` using `rustls` + `ring` and strict redirect validation.
pub fn build_http_client(
    timeout_secs: u64,
    allowed_custom_host: Option<String>,
) -> Result<Client, UpdateError> {
    ensure_rustls_ring_provider();
    let redirect_policy = Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error(std::io::Error::other("too many redirects"));
        }
        let next_url = attempt.url().as_str();
        if let Err(err) = validate_download_url(next_url, allowed_custom_host.as_deref()) {
            return attempt.error(std::io::Error::other(err.to_string()));
        }
        attempt.follow()
    });

    Client::builder()
        .user_agent(format!("Pawsh/{CURRENT_APP_VERSION}"))
        .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .timeout(Duration::from_secs(timeout_secs.max(1)))
        .redirect(redirect_policy)
        .build()
        .map_err(|err| UpdateError::Network(err.to_string()))
}

/// Parses a SemVer string with an optional leading `'v'` or `'V'`.
pub fn parse_semver(raw: &str) -> Result<Version, UpdateError> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    Version::parse(stripped).map_err(|_| UpdateError::InvalidVersion(raw.to_string()))
}

/// Returns `true` when `candidate` is strictly newer than `current` according to SemVer.
pub fn is_newer_version(current: &str, candidate: &str) -> Result<bool, UpdateError> {
    let cur = parse_semver(current)?;
    let cand = parse_semver(candidate)?;
    Ok(cand > cur)
}

#[derive(Deserialize)]
struct ManifestLocalizedNotes {
    #[serde(default)]
    en: Option<String>,
    #[serde(rename = "zh-CN", alias = "zh_CN", alias = "zh", default)]
    zh_cn: Option<String>,
}

#[derive(Deserialize)]
struct ManifestDocument {
    #[serde(rename = "schemaVersion")]
    schema_version: u32,
    version: String,
    tag: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(rename = "publishedAt", default)]
    published_at: String,
    #[serde(rename = "releaseUrl")]
    release_url: String,
    #[serde(rename = "checksumsUrl", default)]
    checksums_url: Option<String>,
    #[serde(rename = "releaseNotes", default)]
    release_notes: Option<String>,
    #[serde(rename = "releaseNotesI18n", default)]
    release_notes_i18n: Option<ManifestLocalizedNotes>,
    #[serde(default)]
    assets: Vec<ManifestAsset>,
}

#[derive(Deserialize)]
struct ManifestAsset {
    os: String,
    arch: String,
    target: String,
    format: String,
    filename: String,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    sha256: Option<String>,
    url: String,
}

/// Parses Pawsh's canonical `release-manifest.json` (schema version 1).
pub fn parse_release_manifest_json(body: &str) -> Result<ReleaseInfo, UpdateError> {
    let doc: ManifestDocument =
        serde_json::from_str(body).map_err(|err| UpdateError::InvalidResponse(err.to_string()))?;
    if doc.schema_version != 1 {
        return Err(UpdateError::InvalidResponse(format!(
            "unsupported manifest schemaVersion: {}",
            doc.schema_version
        )));
    }
    let _ = parse_semver(&doc.version)?;
    let assets = doc
        .assets
        .into_iter()
        .map(|a| ReleaseAsset {
            os: a.os,
            arch: a.arch,
            target: a.target,
            format: a.format,
            filename: a.filename,
            primary: a.primary,
            size: a.size,
            sha256: a
                .sha256
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| is_valid_sha256_hex(s)),
            url: a.url,
        })
        .collect();

    let (raw_en_notes, raw_zh_notes) = match doc.release_notes_i18n {
        Some(i18n) => (i18n.en.or(doc.release_notes), i18n.zh_cn),
        None => (doc.release_notes, None),
    };
    let notes = raw_en_notes
        .as_deref()
        .map(clean_release_notes)
        .filter(|s| !s.is_empty());
    let notes_zh_cn = raw_zh_notes
        .as_deref()
        .map(clean_release_notes)
        .filter(|s| !s.is_empty());

    Ok(ReleaseInfo {
        version: doc.version,
        tag: doc.tag,
        prerelease: doc.prerelease,
        published_at: doc.published_at,
        release_url: doc.release_url,
        checksums_url: doc.checksums_url,
        notes,
        notes_zh_cn,
        assets,
    })
}

/// Parses a `SHA256SUMS.txt` file into a `filename -> lowercase_hex_digest` map.
pub fn parse_sha256sums(body: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let Some(hash_raw) = parts.next() else {
            continue;
        };
        let Some(rest) = parts.next() else {
            continue;
        };
        let hash = hash_raw.trim().to_ascii_lowercase();
        if !is_valid_sha256_hex(&hash) {
            continue;
        }
        let filename = rest.trim().trim_start_matches('*').trim();
        if !filename.is_empty() {
            map.insert(filename.to_string(), hash);
        }
    }
    map
}

#[inline]
fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

const NOTES_EN_START: &str = "<!-- pawsh:notes:en:start -->";
const NOTES_EN_END: &str = "<!-- pawsh:notes:en:end -->";
const NOTES_ZH_START: &str = "<!-- pawsh:notes:zh-CN:start -->";
const NOTES_ZH_END: &str = "<!-- pawsh:notes:zh-CN:end -->";

fn extract_marked_block<'a>(raw: &'a str, start_marker: &str, end_marker: &str) -> Option<&'a str> {
    let start_idx = raw.find(start_marker)?;
    let content_start = start_idx + start_marker.len();
    let end_rel = raw[content_start..].find(end_marker)?;
    Some(raw[content_start..content_start + end_rel].trim())
}

/// Extracts bilingual `(en, zh-CN)` release notes from a GitHub Release Markdown body.
///
/// Prefers explicit `<!-- pawsh:notes:en:start -->` / `<!-- pawsh:notes:zh-CN:start -->`
/// markers emitted by `generate-release-manifest.py` and falls back cleanly to
/// [`clean_release_notes`] for legacy or hand-written bodies.
pub fn extract_localized_github_notes(raw: &str) -> (Option<String>, Option<String>) {
    let normalized = raw.replace("\r\n", "\n");
    if let Some(en_block) = extract_marked_block(&normalized, NOTES_EN_START, NOTES_EN_END) {
        let en = Some(clean_release_notes(en_block)).filter(|s| !s.is_empty());
        let zh = extract_marked_block(&normalized, NOTES_ZH_START, NOTES_ZH_END)
            .map(clean_release_notes)
            .filter(|s| !s.is_empty());
        return (en, zh);
    }

    let cleaned = clean_release_notes(&normalized);
    let en = (!cleaned.is_empty()).then_some(cleaned);
    (en, None)
}

/// Strips auto-generated `## Downloads — Pawsh ...` tables, wrapper `<details>` blocks,
/// HTML comments, and banner headings from release notes so the UI presents only clean changelog text.
pub fn clean_release_notes(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n");
    let trimmed = normalized.trim();

    // Handle legacy Downloads-first format (`## Downloads ...\n---\n<changelog>`).
    let without_legacy_header = if trimmed.starts_with("## Downloads") {
        if let Some(sep_idx) = trimmed.find("\n---\n") {
            trimmed[sep_idx + "\n---\n".len()..].trim()
        } else if let Some(sep_idx) = trimmed.find("\n---") {
            trimmed[sep_idx + "\n---".len()..].trim()
        } else {
            ""
        }
    } else {
        trimmed
    };

    // Handle Notes-first format (`<changelog>\n---\n\n## Downloads ...`).
    let without_trailing_downloads =
        if let Some(dl_idx) = without_legacy_header.find("\n## Downloads") {
            let prefix = without_legacy_header[..dl_idx].trim_end();
            prefix.strip_suffix("---").unwrap_or(prefix).trim()
        } else {
            without_legacy_header
        };

    // Strip optional top banner heading (`## What's New in Pawsh ...`) and trailing Full Changelog line.
    let mut out = String::with_capacity(without_trailing_downloads.len());
    let mut blank_run = 0usize;
    let mut in_comment = false;
    let mut in_details = false;
    let mut skipped_banner = false;

    for line in without_trailing_downloads.lines() {
        let t = line.trim();
        if in_comment {
            if t.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if t.starts_with("<!--") {
            if !t.contains("-->") {
                in_comment = true;
            }
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if in_details {
            if lower.starts_with("</details") {
                in_details = false;
            }
            continue;
        }
        if lower.starts_with("<details") {
            in_details = true;
            continue;
        }
        if !skipped_banner && out.is_empty() && t.starts_with("## What's New") {
            skipped_banner = true;
            continue;
        }
        if t.starts_with("**Full Changelog**:") {
            continue;
        }
        if t.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line.trim_end());
        }
    }
    out.trim().to_string()
}

struct ParsedGithubRelease {
    info: ReleaseInfo,
    manifest_url: Option<String>,
    checksums_url: Option<String>,
}

/// Parses a single GitHub Releases REST API JSON object (`Ok(None)` for drafts).
pub fn parse_github_release_json(value: &Value) -> Result<Option<ReleaseInfo>, UpdateError> {
    Ok(parse_github_release_internal(value)?.map(|p| p.info))
}

fn parse_github_release_internal(
    value: &Value,
) -> Result<Option<ParsedGithubRelease>, UpdateError> {
    let obj = value
        .as_object()
        .ok_or_else(|| UpdateError::InvalidResponse("release JSON must be an object".into()))?;
    if obj.get("draft").and_then(Value::as_bool).unwrap_or(false) {
        return Ok(None);
    }
    let tag = obj
        .get("tag_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| UpdateError::InvalidResponse("missing tag_name".into()))?;
    let parsed_ver = parse_semver(tag)?;
    let version = parsed_ver.to_string();
    let prerelease = obj
        .get("prerelease")
        .and_then(Value::as_bool)
        .unwrap_or(!parsed_ver.pre.is_empty());
    let published_at = obj
        .get("published_at")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let release_url = obj
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let (notes, notes_zh_cn) = obj
        .get("body")
        .and_then(Value::as_str)
        .map_or((None, None), extract_localized_github_notes);

    let mut manifest_url = None;
    let mut checksums_url = None;
    let mut assets = Vec::new();

    if let Some(raw_assets) = obj.get("assets").and_then(Value::as_array) {
        for raw_asset in raw_assets {
            let Some(aobj) = raw_asset.as_object() else {
                continue;
            };
            let Some(name) = aobj.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(url) = aobj.get("browser_download_url").and_then(Value::as_str) else {
                continue;
            };
            let size = aobj.get("size").and_then(Value::as_u64).unwrap_or(0);

            if name == "release-manifest.json" {
                manifest_url = Some(url.to_string());
                continue;
            }
            if name == "SHA256SUMS.txt" {
                checksums_url = Some(url.to_string());
                continue;
            }

            if let Some((os, arch, target, format, primary)) = infer_asset_metadata(name) {
                let sha256 = aobj
                    .get("digest")
                    .and_then(Value::as_str)
                    .and_then(|d| d.strip_prefix("sha256:"))
                    .map(str::to_ascii_lowercase)
                    .filter(|s| is_valid_sha256_hex(s));
                assets.push(ReleaseAsset {
                    os: os.to_string(),
                    arch: arch.to_string(),
                    target: target.to_string(),
                    format: format.to_string(),
                    filename: name.to_string(),
                    primary,
                    size,
                    sha256,
                    url: url.to_string(),
                });
            }
        }
    }

    Ok(Some(ParsedGithubRelease {
        info: ReleaseInfo {
            version,
            tag: tag.to_string(),
            prerelease,
            published_at,
            release_url,
            checksums_url: checksums_url.clone(),
            notes,
            notes_zh_cn,
            assets,
        },
        manifest_url,
        checksums_url,
    }))
}

fn infer_asset_metadata(
    filename: &str,
) -> Option<(&'static str, &'static str, &'static str, &'static str, bool)> {
    const SUFFIX_MAP: &[(&str, &str, &str, &str, &str, bool)] = &[
        (
            "-macos-arm64.dmg",
            "macos",
            "arm64",
            "aarch64-apple-darwin",
            "dmg",
            true,
        ),
        (
            "-macos-x86_64.dmg",
            "macos",
            "x86_64",
            "x86_64-apple-darwin",
            "dmg",
            true,
        ),
        (
            "-windows-x86_64-setup.exe",
            "windows",
            "x86_64",
            "x86_64-pc-windows-msvc",
            "exe",
            true,
        ),
        (
            "-windows-x86_64.zip",
            "windows",
            "x86_64",
            "x86_64-pc-windows-msvc",
            "zip",
            false,
        ),
        (
            "-windows-arm64-setup.exe",
            "windows",
            "arm64",
            "aarch64-pc-windows-msvc",
            "exe",
            true,
        ),
        (
            "-windows-arm64.zip",
            "windows",
            "arm64",
            "aarch64-pc-windows-msvc",
            "zip",
            false,
        ),
        (
            "-linux-x86_64.AppImage",
            "linux",
            "x86_64",
            "x86_64-unknown-linux-gnu",
            "appimage",
            true,
        ),
        (
            "-linux-x86_64.deb",
            "linux",
            "x86_64",
            "x86_64-unknown-linux-gnu",
            "deb",
            false,
        ),
        (
            "-linux-x86_64.rpm",
            "linux",
            "x86_64",
            "x86_64-unknown-linux-gnu",
            "rpm",
            false,
        ),
        (
            "-linux-x86_64.tar.gz",
            "linux",
            "x86_64",
            "x86_64-unknown-linux-gnu",
            "tar.gz",
            false,
        ),
        (
            "-linux-arm64.AppImage",
            "linux",
            "arm64",
            "aarch64-unknown-linux-gnu",
            "appimage",
            true,
        ),
        (
            "-linux-arm64.deb",
            "linux",
            "arm64",
            "aarch64-unknown-linux-gnu",
            "deb",
            false,
        ),
        (
            "-linux-arm64.rpm",
            "linux",
            "arm64",
            "aarch64-unknown-linux-gnu",
            "rpm",
            false,
        ),
        (
            "-linux-arm64.tar.gz",
            "linux",
            "arm64",
            "aarch64-unknown-linux-gnu",
            "tar.gz",
            false,
        ),
    ];

    for &(suffix, os, arch, target, format, primary) in SUFFIX_MAP {
        if filename.ends_with(suffix) {
            return Some((os, arch, target, format, primary));
        }
    }
    None
}

fn check_rate_limit(status: StatusCode, headers: &HeaderMap, body: &str) -> Option<UpdateError> {
    if status != StatusCode::FORBIDDEN && status != StatusCode::TOO_MANY_REQUESTS {
        return None;
    }
    let remaining_zero = headers
        .get("x-ratelimit-remaining")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|s| s.trim() == "0");
    let mentions_limit = body.to_ascii_lowercase().contains("rate limit");
    if !remaining_zero && status != StatusCode::TOO_MANY_REQUESTS && !mentions_limit {
        return None;
    }
    let reset_epoch = headers
        .get("x-ratelimit-reset")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .or_else(|| {
            headers
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
        });
    Some(UpdateError::RateLimited { reset_epoch })
}

async fn fetch_text_with_url_check(
    client: &Client,
    url: &str,
    allowed_custom_host: Option<&str>,
    accept: &str,
    timeout_secs: u64,
) -> Result<(StatusCode, HeaderMap, String), UpdateError> {
    validate_download_url(url, allowed_custom_host)?;
    let resp = client
        .get(url)
        .header(ACCEPT, accept)
        .timeout(Duration::from_secs(timeout_secs))
        .send()
        .await
        .map_err(|err| UpdateError::Network(err.to_string()))?;
    let status = resp.status();
    let headers = resp.headers().clone();
    let text = resp
        .text()
        .await
        .map_err(|err| UpdateError::Network(err.to_string()))?;
    Ok((status, headers, text))
}

async fn enrich_release_from_helpers(
    client: &Client,
    endpoint: &UpdateEndpoint,
    mut parsed: ParsedGithubRelease,
) -> ReleaseInfo {
    let custom_host = endpoint.allowed_custom_host.as_deref();
    if let Some(manifest_url) = &parsed.manifest_url
        && let Ok((status, _, body)) = fetch_text_with_url_check(
            client,
            manifest_url,
            custom_host,
            "application/json",
            DEFAULT_TIMEOUT_SECS,
        )
        .await
        && status.is_success()
        && let Ok(mut manifest_info) = parse_release_manifest_json(&body)
    {
        if manifest_info.notes.is_none() {
            manifest_info.notes = parsed.info.notes.take();
        }
        if manifest_info.notes_zh_cn.is_none() {
            manifest_info.notes_zh_cn = parsed.info.notes_zh_cn.take();
        }
        return manifest_info;
    }

    if let Some(sums_url) = &parsed.checksums_url
        && let Ok((status, _, body)) = fetch_text_with_url_check(
            client,
            sums_url,
            custom_host,
            "text/plain",
            DEFAULT_TIMEOUT_SECS,
        )
        .await
        && status.is_success()
    {
        let sums = parse_sha256sums(&body);
        for asset in &mut parsed.info.assets {
            if asset.sha256.is_none()
                && let Some(digest) = sums.get(&asset.filename)
            {
                asset.sha256 = Some(digest.clone());
            }
        }
    }

    parsed.info
}

/// Fetches the latest applicable release from `endpoint` for the configured `channel`.
///
/// For `UpdateChannel::Stable`, this prefers `{web_base_url}/releases/latest/download/release-manifest.json`
/// so normal checks bypass the unauthenticated GitHub REST API rate limit.
pub async fn fetch_latest_release(
    client: &Client,
    endpoint: &UpdateEndpoint,
    channel: UpdateChannel,
    current_version: &str,
) -> Result<Option<ReleaseInfo>, UpdateError> {
    let custom_host = endpoint.allowed_custom_host.as_deref();

    match channel {
        UpdateChannel::Stable => {
            let manifest_url = format!(
                "{}/releases/latest/download/release-manifest.json",
                endpoint.web_base_url.trim_end_matches('/')
            );
            match fetch_text_with_url_check(
                client,
                &manifest_url,
                custom_host,
                "application/json",
                DEFAULT_TIMEOUT_SECS,
            )
            .await
            {
                Ok((status, _, body)) if status.is_success() => {
                    let mut info = parse_release_manifest_json(&body)?;
                    // Only make the optional GitHub API call for release notes when newer
                    // and the manifest does not already embed release notes.
                    if is_newer_version(current_version, &info.version).unwrap_or(false)
                        && info.notes.is_none()
                    {
                        let tag_url = format!(
                            "{}/releases/tags/{}",
                            endpoint.api_base_url.trim_end_matches('/'),
                            info.tag
                        );
                        if let Ok((n_status, _, n_body)) = fetch_text_with_url_check(
                            client,
                            &tag_url,
                            custom_host,
                            "application/vnd.github+json",
                            NOTES_TIMEOUT_SECS,
                        )
                        .await
                            && n_status.is_success()
                            && let Ok(val) = serde_json::from_str::<Value>(&n_body)
                            && let Some(raw_notes) = val.get("body").and_then(Value::as_str)
                        {
                            let (en, zh) = extract_localized_github_notes(raw_notes);
                            if en.is_some() {
                                info.notes = en;
                            }
                            if zh.is_some() && info.notes_zh_cn.is_none() {
                                info.notes_zh_cn = zh;
                            }
                        }
                    }
                    return Ok(Some(info));
                }
                Ok((status, _, _)) if status == StatusCode::NOT_FOUND => {
                    // Fall through to GitHub REST API `/releases/latest`.
                }
                Ok((status, headers, body)) => {
                    if let Some(rl) = check_rate_limit(status, &headers, &body) {
                        return Err(rl);
                    }
                    return Err(UpdateError::Network(format!(
                        "manifest request returned HTTP {status}"
                    )));
                }
                Err(UpdateError::UntrustedUrl(u)) => return Err(UpdateError::UntrustedUrl(u)),
                Err(err) => {
                    tracing::debug!(%err, "manifest endpoint unavailable; falling back to GitHub API");
                }
            }

            let api_url = format!(
                "{}/releases/latest",
                endpoint.api_base_url.trim_end_matches('/')
            );
            let (status, headers, body) = fetch_text_with_url_check(
                client,
                &api_url,
                custom_host,
                "application/vnd.github+json",
                DEFAULT_TIMEOUT_SECS,
            )
            .await?;
            if status == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            if let Some(rl) = check_rate_limit(status, &headers, &body) {
                return Err(rl);
            }
            if !status.is_success() {
                return Err(UpdateError::Network(format!(
                    "GitHub API returned HTTP {status}"
                )));
            }
            let val: Value = serde_json::from_str(&body)
                .map_err(|err| UpdateError::InvalidResponse(err.to_string()))?;
            let Some(parsed) = parse_github_release_internal(&val)? else {
                return Ok(None);
            };
            Ok(Some(
                enrich_release_from_helpers(client, endpoint, parsed).await,
            ))
        }
        UpdateChannel::Prerelease => {
            let api_url = format!(
                "{}/releases?per_page=10",
                endpoint.api_base_url.trim_end_matches('/')
            );
            let (status, headers, body) = fetch_text_with_url_check(
                client,
                &api_url,
                custom_host,
                "application/vnd.github+json",
                DEFAULT_TIMEOUT_SECS,
            )
            .await?;
            if status == StatusCode::NOT_FOUND {
                return Ok(None);
            }
            if let Some(rl) = check_rate_limit(status, &headers, &body) {
                return Err(rl);
            }
            if !status.is_success() {
                return Err(UpdateError::Network(format!(
                    "GitHub API returned HTTP {status}"
                )));
            }
            let val: Value = serde_json::from_str(&body)
                .map_err(|err| UpdateError::InvalidResponse(err.to_string()))?;
            let arr = val
                .as_array()
                .ok_or_else(|| UpdateError::InvalidResponse("expected releases array".into()))?;

            let mut best: Option<(Version, ParsedGithubRelease)> = None;
            for item in arr {
                let Ok(Some(parsed)) = parse_github_release_internal(item) else {
                    continue;
                };
                let Ok(ver) = parse_semver(&parsed.info.version) else {
                    continue;
                };
                let is_better = best.as_ref().is_none_or(|(best_ver, _)| ver > *best_ver);
                if is_better {
                    best = Some((ver, parsed));
                }
            }

            let Some((_, winner)) = best else {
                return Ok(None);
            };
            Ok(Some(
                enrich_release_from_helpers(client, endpoint, winner).await,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const SAMPLE_MANIFEST_SHA: &str =
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn sample_manifest_json(base: &str, version: &str, prerelease: bool) -> String {
        let assets: Vec<Value> = [
            (
                "macos",
                "arm64",
                "aarch64-apple-darwin",
                "dmg",
                format!("Pawsh-{version}-macos-arm64.dmg"),
                true,
            ),
            (
                "macos",
                "x86_64",
                "x86_64-apple-darwin",
                "dmg",
                format!("Pawsh-{version}-macos-x86_64.dmg"),
                true,
            ),
            (
                "windows",
                "x86_64",
                "x86_64-pc-windows-msvc",
                "exe",
                format!("Pawsh-{version}-windows-x86_64-setup.exe"),
                true,
            ),
            (
                "windows",
                "x86_64",
                "x86_64-pc-windows-msvc",
                "zip",
                format!("Pawsh-{version}-windows-x86_64.zip"),
                false,
            ),
            (
                "windows",
                "arm64",
                "aarch64-pc-windows-msvc",
                "exe",
                format!("Pawsh-{version}-windows-arm64-setup.exe"),
                true,
            ),
            (
                "windows",
                "arm64",
                "aarch64-pc-windows-msvc",
                "zip",
                format!("Pawsh-{version}-windows-arm64.zip"),
                false,
            ),
            (
                "linux",
                "x86_64",
                "x86_64-unknown-linux-gnu",
                "appimage",
                format!("Pawsh-{version}-linux-x86_64.AppImage"),
                true,
            ),
            (
                "linux",
                "x86_64",
                "x86_64-unknown-linux-gnu",
                "deb",
                format!("Pawsh-{version}-linux-x86_64.deb"),
                false,
            ),
            (
                "linux",
                "x86_64",
                "x86_64-unknown-linux-gnu",
                "rpm",
                format!("Pawsh-{version}-linux-x86_64.rpm"),
                false,
            ),
            (
                "linux",
                "x86_64",
                "x86_64-unknown-linux-gnu",
                "tar.gz",
                format!("Pawsh-{version}-linux-x86_64.tar.gz"),
                false,
            ),
            (
                "linux",
                "arm64",
                "aarch64-unknown-linux-gnu",
                "appimage",
                format!("Pawsh-{version}-linux-arm64.AppImage"),
                true,
            ),
            (
                "linux",
                "arm64",
                "aarch64-unknown-linux-gnu",
                "deb",
                format!("Pawsh-{version}-linux-arm64.deb"),
                false,
            ),
            (
                "linux",
                "arm64",
                "aarch64-unknown-linux-gnu",
                "rpm",
                format!("Pawsh-{version}-linux-arm64.rpm"),
                false,
            ),
            (
                "linux",
                "arm64",
                "aarch64-unknown-linux-gnu",
                "tar.gz",
                format!("Pawsh-{version}-linux-arm64.tar.gz"),
                false,
            ),
        ]
        .into_iter()
        .map(|(os, arch, target, format, filename, primary)| {
            serde_json::json!({
                "os": os,
                "arch": arch,
                "target": target,
                "format": format,
                "filename": filename,
                "primary": primary,
                "size": 1024,
                "sha256": SAMPLE_MANIFEST_SHA,
                "url": format!("{base}/download/{filename}"),
            })
        })
        .collect();

        serde_json::json!({
            "schemaVersion": 1,
            "name": "Pawsh",
            "version": version,
            "tag": format!("v{version}"),
            "prerelease": prerelease,
            "publishedAt": "2026-12-20T08:00:00Z",
            "releaseUrl": format!("{base}/releases/tag/v{version}"),
            "checksumsUrl": format!("{base}/download/SHA256SUMS.txt"),
            "assets": assets,
        })
        .to_string()
    }

    async fn spawn_mock_http(
        routes: Vec<(String, u16, Vec<(String, String)>, String)>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let routes_c = routes.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = sock.read(&mut buf).await else {
                        return;
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, extra_headers, body) =
                        routes_c.iter().find(|(p, _, _, _)| p == path).map_or_else(
                            || (404, Vec::new(), "not found".to_string()),
                            |(_, s, h, b)| (*s, h.clone(), b.clone()),
                        );
                    let reason = match status {
                        200 => "OK",
                        403 => "Forbidden",
                        404 => "Not Found",
                        429 => "Too Many Requests",
                        _ => "Status",
                    };
                    let mut resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
                        body.len()
                    );
                    for (k, v) in extra_headers {
                        use std::fmt::Write as _;
                        let _ = write!(resp, "{k}: {v}\r\n");
                    }
                    resp.push_str("\r\n");
                    resp.push_str(&body);
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        (base, handle)
    }

    #[test]
    fn parse_semver_and_is_newer_version() {
        assert!(is_newer_version("0.1.0", "0.2.0").unwrap());
        assert!(is_newer_version("0.1.0", "v0.1.1").unwrap());
        assert!(is_newer_version("0.2.0-alpha.1", "0.2.0").unwrap());
        assert!(is_newer_version("0.2.0-alpha.1", "0.2.0-beta.1").unwrap());
        assert!(!is_newer_version("0.2.0", "0.2.0").unwrap());
        assert!(!is_newer_version("0.2.0", "0.1.9").unwrap());
        assert!(parse_semver("not-a-version").is_err());
    }

    #[test]
    fn validate_download_url_enforces_https_and_trusted_hosts() {
        assert!(
            validate_download_url(
                "https://github.com/laolarou726/Pawsh/releases/latest/download/release-manifest.json",
                None
            )
            .is_ok()
        );
        assert!(
            validate_download_url("https://objects.githubusercontent.com/some/asset", None).is_ok()
        );
        assert!(validate_download_url("http://github.com/laolarou726/Pawsh", None).is_err());
        assert!(validate_download_url("https://evil.example.com/pawsh.exe", None).is_err());
        assert!(validate_download_url("https://user:pass@github.com/file", None).is_err());
        assert!(validate_download_url("http://127.0.0.1:8080/a", None).is_err());
        assert!(validate_download_url("http://127.0.0.1:8080/a", Some("127.0.0.1")).is_ok());
    }

    #[test]
    fn parse_manifest_rejects_wrong_schema_and_parses_all_14_assets() {
        let json = sample_manifest_json(
            "https://github.com/laolarou726/Pawsh/releases",
            "0.2.0",
            false,
        );
        let parsed = parse_release_manifest_json(&json).unwrap();
        assert_eq!(parsed.version, "0.2.0");
        assert_eq!(parsed.tag, "v0.2.0");
        assert_eq!(parsed.assets.len(), 14);
        assert!(
            parsed
                .assets
                .iter()
                .all(|a| a.sha256.as_deref() == Some(SAMPLE_MANIFEST_SHA))
        );

        let bad = r#"{"schemaVersion":2,"version":"0.2.0","tag":"v0.2.0","releaseUrl":"https://github.com"}"#;
        assert!(parse_release_manifest_json(bad).is_err());
    }

    #[test]
    fn parse_sha256sums_and_clean_release_notes() {
        let sums = format!(
            "# comment\n{SAMPLE_MANIFEST_SHA}  Pawsh-0.2.0-windows-x86_64-setup.exe\n{} *Pawsh-0.2.0-macos-arm64.dmg\nbadline\n",
            "abcdef0123456789".repeat(4)
        );
        let map = parse_sha256sums(&sums);
        assert_eq!(
            map.get("Pawsh-0.2.0-windows-x86_64-setup.exe")
                .map(String::as_str),
            Some(SAMPLE_MANIFEST_SHA)
        );
        assert_eq!(map.len(), 2);

        let raw_notes = "## Downloads — Pawsh `v0.2.0`\n\n| File | Size |\n| --- | --- |\n| a | 1 MB |\n\n---\n\n## What's Changed\n\n\n* Added auto-update\n";
        assert_eq!(
            clean_release_notes(raw_notes),
            "## What's Changed\n\n* Added auto-update"
        );

        let bilingual_body = "\
## What's New in Pawsh `v0.4.0`

<!-- pawsh:notes:en:start -->
### Highlights

- Added **tab groups**
<!-- pawsh:notes:en:end -->

<details>
<summary>简体中文更新日志 / Release Notes (zh-CN)</summary>

<!-- pawsh:notes:zh-CN:start -->
### 亮点

- 新增**标签分组**
<!-- pawsh:notes:zh-CN:end -->

</details>

**Full Changelog**: [`v0.3.0...v0.4.0`](https://github.com/laolarou726/Pawsh/compare/v0.3.0...v0.4.0)

---

## Downloads — Pawsh `v0.4.0`
| File | Size |
";
        let (en, zh) = extract_localized_github_notes(bilingual_body);
        assert_eq!(
            en.as_deref(),
            Some("### Highlights\n\n- Added **tab groups**")
        );
        assert_eq!(zh.as_deref(), Some("### 亮点\n\n- 新增**标签分组**"));
        assert_eq!(
            clean_release_notes(bilingual_body),
            "### Highlights\n\n- Added **tab groups**"
        );
    }

    #[tokio::test]
    async fn fetch_latest_stable_prefers_manifest_embedded_bilingual_notes() {
        let mut manifest_val: Value = serde_json::from_str(&sample_manifest_json(
            "https://github.com/laolarou726/Pawsh/releases",
            "0.4.0",
            false,
        ))
        .unwrap();
        manifest_val["releaseNotes"] = Value::String("### Highlights\n\n- New minimap".into());
        manifest_val["releaseNotesI18n"] = serde_json::json!({
            "en": "### Highlights\n\n- New minimap",
            "zh-CN": "### 亮点\n\n- 新增小地图"
        });
        let (base, server) = spawn_mock_http(vec![(
            "/releases/latest/download/release-manifest.json".to_string(),
            200,
            vec![("Content-Type".into(), "application/json".into())],
            manifest_val.to_string(),
        )])
        .await;
        let ep = UpdateEndpoint::for_local_server(&base);
        let client = build_http_client(5, ep.allowed_custom_host.clone()).unwrap();
        let info = fetch_latest_release(&client, &ep, UpdateChannel::Stable, "0.3.0")
            .await
            .unwrap()
            .expect("expected release");
        assert_eq!(
            info.localized_notes(Locale::En),
            Some("### Highlights\n\n- New minimap")
        );
        assert_eq!(
            info.localized_notes(Locale::ZhCn),
            Some("### 亮点\n\n- 新增小地图")
        );
        server.abort();
    }

    #[tokio::test]
    async fn fetch_latest_stable_uses_manifest_and_attaches_notes() {
        let manifest_path = "/releases/latest/download/release-manifest.json".to_string();
        let notes_path = "/releases/tags/v0.2.0".to_string();
        let (base, server) = spawn_mock_http(vec![
            (
                manifest_path,
                200,
                vec![("Content-Type".into(), "application/json".into())],
                sample_manifest_json(
                    "https://github.com/laolarou726/Pawsh/releases",
                    "0.2.0",
                    false,
                ),
            ),
            (
                notes_path,
                200,
                vec![("Content-Type".into(), "application/json".into())],
                serde_json::json!({
                    "body": "## Downloads — Pawsh `v0.2.0`\n\n---\n\n* Faster startup\n"
                })
                .to_string(),
            ),
        ])
        .await;
        let ep = UpdateEndpoint::for_local_server(&base);
        let client = build_http_client(5, ep.allowed_custom_host.clone()).unwrap();
        let info = fetch_latest_release(&client, &ep, UpdateChannel::Stable, "0.1.0")
            .await
            .unwrap()
            .expect("expected release");
        assert_eq!(info.version, "0.2.0");
        assert_eq!(info.assets.len(), 14);
        assert_eq!(info.notes.as_deref(), Some("* Faster startup"));
        server.abort();
    }

    #[tokio::test]
    async fn fetch_latest_stable_falls_back_to_api_and_sha256sums() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());
        let base_c = base.clone();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let b = base_c.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let Ok(n) = sock.read(&mut buf).await else {
                        return;
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, body) = match path {
                        "/releases/latest" => (
                            200,
                            serde_json::json!({
                                "tag_name": "v0.3.0",
                                "draft": false,
                                "prerelease": false,
                                "published_at": "2026-12-20T09:00:00Z",
                                "html_url": format!("{b}/releases/tag/v0.3.0"),
                                "body": "Release 0.3.0 notes",
                                "assets": [
                                    {
                                        "name": "Pawsh-0.3.0-windows-x86_64-setup.exe",
                                        "size": 2048,
                                        "browser_download_url": format!("{b}/download/Pawsh-0.3.0-windows-x86_64-setup.exe")
                                    },
                                    {
                                        "name": "SHA256SUMS.txt",
                                        "size": 120,
                                        "browser_download_url": format!("{b}/download/SHA256SUMS.txt")
                                    }
                                ]
                            })
                            .to_string(),
                        ),
                        "/download/SHA256SUMS.txt" => (
                            200,
                            format!("{SAMPLE_MANIFEST_SHA}  Pawsh-0.3.0-windows-x86_64-setup.exe\n"),
                        ),
                        _ => (404, "not found".to_string()),
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let ep = UpdateEndpoint::for_local_server(&base);
        let client = build_http_client(5, ep.allowed_custom_host.clone()).unwrap();
        let info = fetch_latest_release(&client, &ep, UpdateChannel::Stable, "0.1.0")
            .await
            .unwrap()
            .expect("expected fallback release");
        assert_eq!(info.version, "0.3.0");
        assert_eq!(info.notes.as_deref(), Some("Release 0.3.0 notes"));
        assert_eq!(info.assets[0].sha256.as_deref(), Some(SAMPLE_MANIFEST_SHA));
        server.abort();
    }

    #[tokio::test]
    async fn fetch_prerelease_picks_highest_semver_and_skips_drafts() {
        let (base, server) = spawn_mock_http(vec![(
            "/releases?per_page=10".to_string(),
            200,
            vec![("Content-Type".into(), "application/json".into())],
            serde_json::json!([
                {
                    "tag_name": "v9.0.0",
                    "draft": true,
                    "prerelease": false,
                    "published_at": "",
                    "html_url": "https://github.com/laolarou726/Pawsh/releases/tag/v9.0.0",
                    "assets": []
                },
                {
                    "tag_name": "v0.2.0-alpha.1",
                    "draft": false,
                    "prerelease": true,
                    "published_at": "",
                    "html_url": "https://github.com/laolarou726/Pawsh/releases/tag/v0.2.0-alpha.1",
                    "assets": []
                },
                {
                    "tag_name": "v0.2.0-beta.2",
                    "draft": false,
                    "prerelease": true,
                    "published_at": "",
                    "html_url": "https://github.com/laolarou726/Pawsh/releases/tag/v0.2.0-beta.2",
                    "assets": []
                }
            ])
            .to_string(),
        )])
        .await;
        let ep = UpdateEndpoint::for_local_server(&base);
        let client = build_http_client(5, ep.allowed_custom_host.clone()).unwrap();
        let info = fetch_latest_release(&client, &ep, UpdateChannel::Prerelease, "0.1.0")
            .await
            .unwrap()
            .expect("expected prerelease");
        assert_eq!(info.version, "0.2.0-beta.2");
        assert!(info.prerelease);
        server.abort();
    }

    #[tokio::test]
    async fn fetch_handles_rate_limit_and_404_gracefully() {
        let (rl_base, rl_srv) = spawn_mock_http(vec![(
            "/releases/latest".to_string(),
            403,
            vec![
                ("x-ratelimit-remaining".into(), "0".into()),
                ("x-ratelimit-reset".into(), "1700000999".into()),
            ],
            r#"{"message":"API rate limit exceeded"}"#.to_string(),
        )])
        .await;
        let ep = UpdateEndpoint::for_local_server(&rl_base);
        let client = build_http_client(5, ep.allowed_custom_host.clone()).unwrap();
        let err = fetch_latest_release(&client, &ep, UpdateChannel::Stable, "0.1.0")
            .await
            .unwrap_err();
        assert_eq!(
            err,
            UpdateError::RateLimited {
                reset_epoch: Some(1_700_000_999)
            }
        );
        rl_srv.abort();

        let (empty_base, empty_srv) = spawn_mock_http(vec![]).await;
        let empty_ep = UpdateEndpoint::for_local_server(&empty_base);
        let empty_client = build_http_client(5, empty_ep.allowed_custom_host.clone()).unwrap();
        let none = fetch_latest_release(&empty_client, &empty_ep, UpdateChannel::Stable, "0.1.0")
            .await
            .unwrap();
        assert!(none.is_none());
        empty_srv.abort();
    }
}
