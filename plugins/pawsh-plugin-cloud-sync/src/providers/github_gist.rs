//! GitHub Gist private encrypted sync provider (`GET`/`POST`/`PATCH` via GitHub REST API).

use super::{
    RemoteFetchResult, RemotePutResult, SyncError, SyncProvider, ensure_rustls_ring_provider,
    parse_and_validate_url,
};
use async_trait::async_trait;
use reqwest::header::{ACCEPT, AUTHORIZATION, ETAG, HeaderMap, HeaderValue};
use reqwest::{Client, StatusCode, Url, redirect};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::time::Duration;
use zeroize::Zeroizing;

pub const DEFAULT_GITHUB_API_BASE: &str = "https://api.github.com";
const GITHUB_GIST_RAW_HOST: &str = "gist.githubusercontent.com";
const MAX_GIST_REDIRECTS: usize = 5;
const CONNECT_TIMEOUT_SECS: u64 = 15;
const REQUEST_TIMEOUT_SECS: u64 = 30;

/// Returns `true` iff `candidate` is allowed to receive our GitHub `Authorization: Bearer` PAT
/// (same origin as `api_url`, or HTTPS `gist.githubusercontent.com` on standard port 443).
fn is_trusted_gist_url(candidate: &Url, api_url: &Url) -> bool {
    let Some(cand_host) = candidate.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let Some(api_host) = api_url.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let same_origin = candidate.scheme() == api_url.scheme()
        && cand_host == api_host
        && candidate.port_or_known_default() == api_url.port_or_known_default();
    let github_raw = candidate.scheme() == "https"
        && cand_host == GITHUB_GIST_RAW_HOST
        && candidate.port_or_known_default() == Some(443);
    same_origin || github_raw
}

/// Syncs the encrypted Pawsh vault to a private GitHub Gist (`"public": false`).
pub struct GitHubGistProvider {
    client: Client,
    api_base: String,
    api_url: Url,
    token: Zeroizing<String>,
    gist_id: String,
    filename: String,
}

#[derive(Deserialize)]
struct GitHubUser {
    login: String,
}

#[derive(Deserialize)]
struct GistFileResponse {
    content: Option<String>,
    #[serde(default)]
    truncated: bool,
    raw_url: Option<String>,
}

#[derive(Deserialize)]
struct GistResponse {
    id: String,
    #[serde(default)]
    files: HashMap<String, GistFileResponse>,
}

impl GitHubGistProvider {
    pub fn new(token: &str, gist_id: &str, filename: &str) -> Result<Self, SyncError> {
        Self::with_api_base(DEFAULT_GITHUB_API_BASE, token, gist_id, filename)
    }

    pub fn with_api_base(
        api_base: &str,
        token: &str,
        gist_id: &str,
        filename: &str,
    ) -> Result<Self, SyncError> {
        let token_trimmed = token.trim().to_string();
        if token_trimmed.is_empty() {
            return Err(SyncError::InvalidConfig(
                "GitHub Personal Access Token (gist scope) is required".to_string(),
            ));
        }
        let filename_trimmed = filename.trim().to_string();
        if filename_trimmed.is_empty()
            || filename_trimmed.contains('/')
            || filename_trimmed.contains('\\')
        {
            return Err(SyncError::InvalidConfig(
                "invalid Gist filename".to_string(),
            ));
        }
        let parsed = parse_and_validate_url(api_base, false)?;
        let clean_base = parsed.as_str().trim_end_matches('/').to_string();
        ensure_rustls_ring_provider();
        let redirect_api_url = parsed.clone();
        let client = Client::builder()
            .user_agent(format!("Pawsh/{}", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
            .redirect(redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= MAX_GIST_REDIRECTS {
                    attempt.error("too many redirects")
                } else if !is_trusted_gist_url(attempt.url(), &redirect_api_url) {
                    attempt.error("refused redirect to untrusted host")
                } else {
                    attempt.follow()
                }
            }))
            .build()
            .map_err(|e| SyncError::Network(e.to_string()))?;

        Ok(Self {
            client,
            api_base: clean_base,
            api_url: parsed,
            token: Zeroizing::new(token_trimmed),
            gist_id: gist_id.trim().to_string(),
            filename: filename_trimmed,
        })
    }

    fn auth_headers(&self) -> Result<HeaderMap, SyncError> {
        let mut headers = HeaderMap::new();
        let auth_val =
            HeaderValue::from_str(&format!("Bearer {}", self.token.as_str())).map_err(|_| {
                SyncError::InvalidConfig("invalid characters in GitHub token".to_string())
            })?;
        headers.insert(AUTHORIZATION, auth_val);
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/vnd.github+json"),
        );
        headers.insert(
            "X-GitHub-Api-Version",
            HeaderValue::from_static("2022-11-28"),
        );
        Ok(headers)
    }
}

#[async_trait]
impl SyncProvider for GitHubGistProvider {
    async fn test_connection(&self) -> Result<String, SyncError> {
        let headers = self.auth_headers()?;
        if self.gist_id.is_empty() {
            let url = format!("{}/user", self.api_base);
            let resp = self
                .client
                .get(&url)
                .headers(headers)
                .send()
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?;
            let status = resp.status();
            if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
                return Err(SyncError::AuthFailed(
                    "GitHub rejected token (verify `gist` permission)".to_string(),
                ));
            }
            if !status.is_success() {
                return Err(SyncError::RemoteStatus {
                    status: status.as_u16(),
                    detail: resp.text().await.unwrap_or_default(),
                });
            }
            let user: GitHubUser = resp
                .json()
                .await
                .map_err(|e| SyncError::InvalidResponse(e.to_string()))?;
            Ok(format!(
                "Connected as @{} (will create a private gist on first push)",
                user.login
            ))
        } else {
            let url = format!("{}/gists/{}", self.api_base, self.gist_id);
            let resp = self
                .client
                .get(&url)
                .headers(headers)
                .send()
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?;
            let status = resp.status();
            if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
                return Err(SyncError::AuthFailed(
                    "GitHub rejected token for this gist".to_string(),
                ));
            }
            if !status.is_success() {
                return Err(SyncError::RemoteStatus {
                    status: status.as_u16(),
                    detail: resp.text().await.unwrap_or_default(),
                });
            }
            let gist: GistResponse = resp
                .json()
                .await
                .map_err(|e| SyncError::InvalidResponse(e.to_string()))?;
            Ok(format!("Connected to GitHub Gist {}", gist.id))
        }
    }

    async fn fetch_envelope(&self) -> Result<Option<RemoteFetchResult>, SyncError> {
        if self.gist_id.is_empty() {
            return Ok(None);
        }
        let headers = self.auth_headers()?;
        let url = format!("{}/gists/{}", self.api_base, self.gist_id);
        let resp = self
            .client
            .get(&url)
            .headers(headers.clone())
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;
        let status = resp.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(SyncError::AuthFailed(
                "GitHub authentication failed".to_string(),
            ));
        }
        if !status.is_success() {
            return Err(SyncError::RemoteStatus {
                status: status.as_u16(),
                detail: resp.text().await.unwrap_or_default(),
            });
        }
        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let gist: GistResponse = resp
            .json()
            .await
            .map_err(|e| SyncError::InvalidResponse(e.to_string()))?;
        let Some(file) = gist.files.get(&self.filename) else {
            return Ok(None);
        };

        let content = if file.truncated {
            let raw_url = file.raw_url.as_deref().ok_or_else(|| {
                SyncError::InvalidResponse("truncated gist missing raw_url".to_string())
            })?;
            let raw_parsed = parse_and_validate_url(raw_url, false)?;
            if !is_trusted_gist_url(&raw_parsed, &self.api_url) {
                return Err(SyncError::InvalidResponse(format!(
                    "refused to fetch truncated gist raw_url from untrusted host '{}'",
                    raw_parsed.host_str().unwrap_or("<none>")
                )));
            }
            let raw_resp = self
                .client
                .get(raw_parsed)
                .headers(headers)
                .send()
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?;
            if !raw_resp.status().is_success() {
                return Err(SyncError::RemoteStatus {
                    status: raw_resp.status().as_u16(),
                    detail: raw_resp.text().await.unwrap_or_default(),
                });
            }
            raw_resp
                .bytes()
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?
                .to_vec()
        } else {
            let Some(text) = &file.content else {
                return Ok(None);
            };
            text.as_bytes().to_vec()
        };

        Ok(Some(RemoteFetchResult {
            envelope_json: content,
            etag,
        }))
    }

    async fn put_envelope(&self, envelope_json: &[u8]) -> Result<RemotePutResult, SyncError> {
        let headers = self.auth_headers()?;
        let content_str = std::str::from_utf8(envelope_json)
            .map_err(|e| SyncError::InvalidResponse(e.to_string()))?;

        let (resp, creating) = if self.gist_id.is_empty() {
            let url = format!("{}/gists", self.api_base);
            let body = json!({
                "description": "Pawsh Encrypted Settings Vault (Zero-Knowledge AES-256-GCM)",
                "public": false,
                "files": {
                    &self.filename: { "content": content_str }
                }
            });
            let resp = self
                .client
                .post(&url)
                .headers(headers)
                .json(&body)
                .send()
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?;
            (resp, true)
        } else {
            let url = format!("{}/gists/{}", self.api_base, self.gist_id);
            let body = json!({
                "files": {
                    &self.filename: { "content": content_str }
                }
            });
            let resp = self
                .client
                .patch(&url)
                .headers(headers)
                .json(&body)
                .send()
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?;
            (resp, false)
        };

        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(SyncError::AuthFailed(
                "GitHub authentication failed (check `gist` scope)".to_string(),
            ));
        }
        if !status.is_success() {
            return Err(SyncError::RemoteStatus {
                status: status.as_u16(),
                detail: resp.text().await.unwrap_or_default(),
            });
        }
        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let gist: GistResponse = resp
            .json()
            .await
            .map_err(|e| SyncError::InvalidResponse(e.to_string()))?;
        Ok(RemotePutResult {
            etag,
            created_gist_id: creating.then_some(gist.id),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_gist_server() -> (String, Arc<Mutex<Option<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let stored: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let stored_srv = Arc::clone(&stored);

        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let stored_ref = Arc::clone(&stored_srv);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 64 * 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");
                    let body = req.split("\r\n\r\n").nth(1).unwrap_or("");

                    let (status, resp_body) = if first_line.starts_with("GET /user ") {
                        ("200 OK", r#"{"login":"pawsh-tester"}"#.to_string())
                    } else if first_line.starts_with("POST /gists ") {
                        let parsed: serde_json::Value =
                            serde_json::from_str(body).unwrap_or_default();
                        assert_eq!(parsed["public"].as_bool(), Some(false));
                        let content = parsed["files"]["pawsh-sync-v1.json"]["content"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        *stored_ref.lock() = Some(content);
                        (
                            "201 Created",
                            r#"{"id":"gist-created-42","files":{}}"#.to_string(),
                        )
                    } else if first_line.starts_with("GET /gists/gist-created-42 ") {
                        let content = stored_ref.lock().clone().unwrap_or_default();
                        let val = json!({
                            "id": "gist-created-42",
                            "files": {
                                "pawsh-sync-v1.json": {
                                    "content": content,
                                    "truncated": false
                                }
                            }
                        });
                        ("200 OK", val.to_string())
                    } else if first_line.starts_with("PATCH /gists/gist-created-42 ") {
                        let parsed: serde_json::Value =
                            serde_json::from_str(body).unwrap_or_default();
                        let content = parsed["files"]["pawsh-sync-v1.json"]["content"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        *stored_ref.lock() = Some(content);
                        (
                            "200 OK",
                            r#"{"id":"gist-created-42","files":{}}"#.to_string(),
                        )
                    } else {
                        ("404 Not Found", "{}".to_string())
                    };

                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        (format!("http://{addr}"), stored)
    }

    #[tokio::test]
    async fn github_gist_auto_creates_private_gist_and_roundtrips_envelope() {
        let (base_url, _store) = spawn_mock_gist_server().await;
        let p_new = GitHubGistProvider::with_api_base(
            &base_url,
            "ghp_mock_token",
            "",
            "pawsh-sync-v1.json",
        )
        .unwrap();

        let msg = p_new.test_connection().await.unwrap();
        assert!(msg.contains("@pawsh-tester"));
        assert!(p_new.fetch_envelope().await.unwrap().is_none());

        let put_res = p_new
            .put_envelope(br#"{"format":"pawsh-cloud-sync"}"#)
            .await
            .unwrap();
        assert_eq!(put_res.created_gist_id.as_deref(), Some("gist-created-42"));

        let p_existing = GitHubGistProvider::with_api_base(
            &base_url,
            "ghp_mock_token",
            "gist-created-42",
            "pawsh-sync-v1.json",
        )
        .unwrap();
        let fetched = p_existing
            .fetch_envelope()
            .await
            .unwrap()
            .expect("envelope");
        assert_eq!(fetched.envelope_json, br#"{"format":"pawsh-cloud-sync"}"#);
        assert_eq!(fetched.etag.as_deref(), Some("\"v1\""));

        let update_res = p_existing.put_envelope(br#"{"rev":2}"#).await.unwrap();
        assert!(update_res.created_gist_id.is_none());
        let fetched2 = p_existing.fetch_envelope().await.unwrap().expect("updated");
        assert_eq!(fetched2.envelope_json, br#"{"rev":2}"#);
    }

    #[test]
    fn trusted_gist_url_rejects_cross_host_and_downgrade_urls() {
        let api = Url::parse(DEFAULT_GITHUB_API_BASE).unwrap();
        assert!(is_trusted_gist_url(
            &Url::parse("https://gist.githubusercontent.com/user/id/raw/file.json").unwrap(),
            &api
        ));
        assert!(is_trusted_gist_url(
            &Url::parse("https://api.github.com/gists/123").unwrap(),
            &api
        ));
        assert!(!is_trusted_gist_url(
            &Url::parse("https://evil.example.com/steal").unwrap(),
            &api
        ));
        assert!(!is_trusted_gist_url(
            &Url::parse("https://gist.githubusercontent.com.evil.com/steal").unwrap(),
            &api
        ));
        assert!(!is_trusted_gist_url(
            &Url::parse("http://gist.githubusercontent.com/user/id/raw/file.json").unwrap(),
            &api
        ));
        assert!(!is_trusted_gist_url(
            &Url::parse("https://gist.githubusercontent.com:8443/raw/file.json").unwrap(),
            &api
        ));
    }

    #[tokio::test]
    async fn truncated_gist_rejects_untrusted_raw_url_and_cross_host_redirect_without_leaking_pat()
    {
        use std::sync::atomic::{AtomicUsize, Ordering};

        // Attacker server on a distinct loopback port: must NEVER receive a request or PAT.
        let attacker_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let attacker_addr = attacker_listener.local_addr().unwrap();
        let attacker_hits = Arc::new(AtomicUsize::new(0));
        let attacker_hits_srv = Arc::clone(&attacker_hits);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = attacker_listener.accept().await {
                attacker_hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                    )
                    .await;
            }
        });

        // Mock Gist API serving 3 truncated-gist scenarios:
        // - `gist-evil`: points `raw_url` directly at attacker server
        // - `gist-redirect`: points `raw_url` at same-origin `/redirect`, which 302s to attacker
        // - `gist-ok`: points `raw_url` at same-origin `/raw/vault.json`
        let api_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_addr = api_listener.local_addr().unwrap();
        let api_base = format!("http://{api_addr}");
        let api_base_srv = api_base.clone();
        let attacker_url = format!("http://{attacker_addr}/steal-pat");

        tokio::spawn(async move {
            while let Ok((mut stream, _)) = api_listener.accept().await {
                let api_base_ref = api_base_srv.clone();
                let attacker_ref = attacker_url.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 16 * 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first_line = req.lines().next().unwrap_or("");

                    let resp = if first_line.starts_with("GET /gists/gist-evil ") {
                        let body = json!({
                            "id": "gist-evil",
                            "files": {
                                "pawsh-sync-v1.json": {
                                    "truncated": true,
                                    "raw_url": attacker_ref
                                }
                            }
                        })
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    } else if first_line.starts_with("GET /gists/gist-redirect ") {
                        let body = json!({
                            "id": "gist-redirect",
                            "files": {
                                "pawsh-sync-v1.json": {
                                    "truncated": true,
                                    "raw_url": format!("{api_base_ref}/redirect")
                                }
                            }
                        })
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    } else if first_line.starts_with("GET /redirect ") {
                        format!(
                            "HTTP/1.1 302 Found\r\nLocation: {attacker_ref}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                    } else if first_line.starts_with("GET /gists/gist-ok ") {
                        let body = json!({
                            "id": "gist-ok",
                            "files": {
                                "pawsh-sync-v1.json": {
                                    "truncated": true,
                                    "raw_url": format!("{api_base_ref}/raw/vault.json")
                                }
                            }
                        })
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    } else if first_line.starts_with("GET /raw/vault.json ") {
                        let body = r#"{"format":"pawsh-cloud-sync","truncated_ok":true}"#;
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    } else {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_string()
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });

        // 1. Direct untrusted cross-host/port raw_url -> rejected before sending any HTTP request.
        let p_evil = GitHubGistProvider::with_api_base(
            &api_base,
            "ghp_super_secret_pat",
            "gist-evil",
            "pawsh-sync-v1.json",
        )
        .unwrap();
        let err = p_evil.fetch_envelope().await.unwrap_err();
        assert!(
            matches!(err, SyncError::InvalidResponse(ref msg) if msg.contains("untrusted host")),
            "expected untrusted host rejection, got {err:?}"
        );
        assert_eq!(attacker_hits.load(Ordering::SeqCst), 0);

        // 2. Same-origin raw_url returning 302 to untrusted host -> redirect refused before PAT leaks.
        let p_redirect = GitHubGistProvider::with_api_base(
            &api_base,
            "ghp_super_secret_pat",
            "gist-redirect",
            "pawsh-sync-v1.json",
        )
        .unwrap();
        assert!(p_redirect.fetch_envelope().await.is_err());
        assert_eq!(attacker_hits.load(Ordering::SeqCst), 0);

        // 3. Trusted same-origin raw_url -> succeeds and returns full envelope.
        let p_ok = GitHubGistProvider::with_api_base(
            &api_base,
            "ghp_super_secret_pat",
            "gist-ok",
            "pawsh-sync-v1.json",
        )
        .unwrap();
        let fetched = p_ok
            .fetch_envelope()
            .await
            .unwrap()
            .expect("truncated envelope");
        assert_eq!(
            fetched.envelope_json,
            br#"{"format":"pawsh-cloud-sync","truncated_ok":true}"#
        );
        assert_eq!(attacker_hits.load(Ordering::SeqCst), 0);
    }
}
