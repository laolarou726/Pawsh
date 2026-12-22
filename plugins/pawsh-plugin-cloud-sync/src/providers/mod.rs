//! Pure-Rust third-party sync provider abstractions and shared HTTP/TLS builder.

pub mod folder;
pub mod github_gist;
pub mod s3;
pub mod webdav;

use crate::config::{
    CloudSyncConfig, ProviderKind, ProviderSecrets, TeamVaultConfig, is_valid_vault_id,
};
use async_trait::async_trait;
use reqwest::{Client, Url};
use std::sync::Once;
use std::time::Duration;
use thiserror::Error;

const CONNECT_TIMEOUT_SECS: u64 = 15;
const REQUEST_TIMEOUT_SECS: u64 = 30;

static RUSTLS_PROVIDER_INIT: Once = Once::new();

/// Errors returned by third-party cloud sync providers.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum SyncError {
    #[error("configuration error: {0}")]
    InvalidConfig(String),
    #[error("authentication failed: {0}")]
    AuthFailed(String),
    #[error("network error: {0}")]
    Network(String),
    #[error("remote server error ({status}): {detail}")]
    RemoteStatus { status: u16, detail: String },
    #[error("invalid response from provider: {0}")]
    InvalidResponse(String),
    #[error("filesystem error: {0}")]
    Io(String),
}

/// Encrypted envelope payload fetched from a remote provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFetchResult {
    pub envelope_json: Vec<u8>,
    pub etag: Option<String>,
}

/// Metadata returned after pushing an encrypted envelope to a remote provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemotePutResult {
    pub etag: Option<String>,
    /// Populated when GitHub Gist auto-creates a new private gist on first push.
    pub created_gist_id: Option<String>,
}

/// Async transport trait implemented by every third-party sync provider.
#[async_trait]
pub trait SyncProvider: Send + Sync {
    /// Verifies connectivity and credentials without mutating remote state.
    async fn test_connection(&self) -> Result<String, SyncError>;

    /// Downloads the remote encrypted envelope JSON, returning `Ok(None)` when no remote
    /// vault exists yet.
    async fn fetch_envelope(&self) -> Result<Option<RemoteFetchResult>, SyncError>;

    /// Uploads (creating or updating) the remote encrypted envelope JSON.
    async fn put_envelope(&self, envelope_json: &[u8]) -> Result<RemotePutResult, SyncError>;
}

/// Installs `rustls`'s pure-Rust `ring` crypto provider once before creating any `reqwest::Client`.
#[allow(
    deprecated,
    reason = "rustls ring default provider installation may emit deprecation warnings across rustls versions"
)]
pub fn ensure_rustls_ring_provider() {
    RUSTLS_PROVIDER_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Builds a pure-Rust `reqwest::Client` using `rustls` + `ring` with conservative timeouts.
pub fn build_http_client() -> Result<Client, SyncError> {
    ensure_rustls_ring_provider();
    Client::builder()
        .user_agent(format!("Pawsh/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
        .build()
        .map_err(|e| SyncError::Network(e.to_string()))
}

#[inline]
pub fn is_loopback_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1" | "[::1]"
    )
}

/// Parses and validates an endpoint URL, requiring HTTPS unless targeting loopback or explicitly
/// opted into LAN HTTP (`allow_insecure_http = true`).
pub fn parse_and_validate_url(raw: &str, allow_insecure_http: bool) -> Result<Url, SyncError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SyncError::InvalidConfig(
            "endpoint URL must not be empty".to_string(),
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(SyncError::InvalidConfig(
            "endpoint URL contains control characters".to_string(),
        ));
    }
    let url = Url::parse(trimmed)
        .map_err(|e| SyncError::InvalidConfig(format!("invalid URL '{trimmed}': {e}")))?;
    let host = url
        .host_str()
        .ok_or_else(|| SyncError::InvalidConfig("endpoint URL is missing a host".to_string()))?;
    match url.scheme() {
        "https" => Ok(url),
        "http" if is_loopback_host(host) || allow_insecure_http => Ok(url),
        "http" => Err(SyncError::InvalidConfig(
            "HTTPS is required (enable 'Allow insecure HTTP' only for trusted LAN servers)"
                .to_string(),
        )),
        other => Err(SyncError::InvalidConfig(format!(
            "unsupported URL scheme '{other}'"
        ))),
    }
}

/// Instantiates the configured [`SyncProvider`] from `config` and unlocked `secrets`.
pub fn build_provider(
    config: &CloudSyncConfig,
    secrets: &ProviderSecrets,
) -> Result<Box<dyn SyncProvider>, SyncError> {
    match config.provider {
        ProviderKind::GitHubGist => Ok(Box::new(github_gist::GitHubGistProvider::new(
            &secrets.github_pat,
            &config.gist_id,
            &config.gist_filename,
        )?)),
        ProviderKind::WebDav => Ok(Box::new(webdav::WebDavProvider::new(
            &config.webdav_url,
            &config.webdav_path,
            &config.webdav_username,
            secrets.webdav_password.clone(),
            config.webdav_auth_mode,
            config.webdav_allow_insecure_http,
        )?)),
        ProviderKind::S3 => Ok(Box::new(s3::S3Provider::new(
            &config.s3_endpoint,
            &config.s3_region,
            &config.s3_bucket,
            &config.s3_object_key,
            &config.s3_access_key_id,
            &secrets.s3_secret_access_key,
            config.s3_force_path_style,
            config.s3_allow_insecure_http,
        )?)),
        ProviderKind::LocalFolder => Ok(Box::new(folder::LocalFolderProvider::new(
            &config.folder_path,
            &config.folder_filename,
        )?)),
    }
}

/// Computes the isolated remote path/filename for a Team Vault namespace (`team/<vault_id>/...`).
pub fn team_namespaced_remote_path(
    base_filename: &str,
    vault_id: &str,
    provider: ProviderKind,
) -> Result<String, SyncError> {
    if !is_valid_vault_id(vault_id) {
        return Err(SyncError::InvalidConfig(format!(
            "invalid team vault_id '{vault_id}'"
        )));
    }
    let clean_base = base_filename.trim().trim_start_matches('/');
    let file_part = if clean_base.is_empty() {
        "pawsh-team-vault-v2.json"
    } else {
        clean_base
    };
    match provider {
        // GitHub Gist filenames cannot contain `/`; flatten deterministically while AAD still binds
        // canonical `team/<vault_id>`.
        ProviderKind::GitHubGist => {
            let safe_leaf = file_part.replace('/', "--");
            Ok(format!("team--{vault_id}--{safe_leaf}"))
        }
        ProviderKind::WebDav | ProviderKind::S3 | ProviderKind::LocalFolder => {
            Ok(format!("team/{vault_id}/{file_part}"))
        }
    }
}

/// Instantiates a namespace-isolated [`SyncProvider`] targeting `team/<vault_id>/...` for a
/// Shared Team Vault.
pub fn build_team_provider(
    config: &CloudSyncConfig,
    secrets: &ProviderSecrets,
    team: &TeamVaultConfig,
) -> Result<Box<dyn SyncProvider>, SyncError> {
    if !is_valid_vault_id(&team.vault_id) {
        return Err(SyncError::InvalidConfig(format!(
            "invalid team vault_id '{}'",
            team.vault_id
        )));
    }
    match config.provider {
        ProviderKind::GitHubGist => {
            let gist_id = team
                .gist_id_override
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&config.gist_id);
            let filename = team_namespaced_remote_path(
                &config.gist_filename,
                &team.vault_id,
                config.provider,
            )?;
            Ok(Box::new(github_gist::GitHubGistProvider::new(
                &secrets.github_pat,
                gist_id,
                &filename,
            )?))
        }
        ProviderKind::WebDav => {
            let path =
                team_namespaced_remote_path(&config.webdav_path, &team.vault_id, config.provider)?;
            Ok(Box::new(webdav::WebDavProvider::new(
                &config.webdav_url,
                &path,
                &config.webdav_username,
                secrets.webdav_password.clone(),
                config.webdav_auth_mode,
                config.webdav_allow_insecure_http,
            )?))
        }
        ProviderKind::S3 => {
            let key = team_namespaced_remote_path(
                &config.s3_object_key,
                &team.vault_id,
                config.provider,
            )?;
            Ok(Box::new(s3::S3Provider::new(
                &config.s3_endpoint,
                &config.s3_region,
                &config.s3_bucket,
                &key,
                &config.s3_access_key_id,
                &secrets.s3_secret_access_key,
                config.s3_force_path_style,
                config.s3_allow_insecure_http,
            )?))
        }
        ProviderKind::LocalFolder => {
            let folder = team
                .folder_override
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&config.folder_path);
            let rel_path = team_namespaced_remote_path(
                &config.folder_filename,
                &team.vault_id,
                config.provider,
            )?;
            Ok(Box::new(folder::LocalFolderProvider::new(
                folder, &rel_path,
            )?))
        }
    }
}
