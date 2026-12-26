//! RFC 4918 WebDAV encrypted sync provider (Nextcloud, OwnCloud, Jianguoyun 坚果云,
//! Synology NAS, Koofr, and generic WebDAV endpoints).

use super::{
    RemoteFetchResult, RemotePutResult, SyncError, SyncProvider, build_http_client,
    parse_and_validate_url,
};
use crate::config::WebDavAuthMode;
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, ETAG, HeaderMap, HeaderValue};
use reqwest::{Client, Method, StatusCode, Url};
use zeroize::Zeroizing;

/// Generic WebDAV sync provider using Basic or Bearer authentication.
pub struct WebDavProvider {
    client: Client,
    base_url: Url,
    relative_segments: Vec<String>,
    username: String,
    password: Zeroizing<String>,
    auth_mode: WebDavAuthMode,
}

impl WebDavProvider {
    pub fn new(
        base_url: &str,
        remote_path: &str,
        username: &str,
        password: String,
        auth_mode: WebDavAuthMode,
        allow_insecure_http: bool,
    ) -> Result<Self, SyncError> {
        let mut parsed = parse_and_validate_url(base_url, allow_insecure_http)?;
        if !parsed.path().ends_with('/') {
            let with_slash = format!("{}/", parsed.path());
            parsed.set_path(&with_slash);
        }

        let segments: Vec<String> = remote_path
            .trim()
            .split('/')
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        if segments.is_empty() || segments.iter().any(|s| s == "." || s == "..") {
            return Err(SyncError::InvalidConfig(
                "WebDAV remote path must be a valid relative path".to_string(),
            ));
        }

        let client = build_http_client()?;
        Ok(Self {
            client,
            base_url: parsed,
            relative_segments: segments,
            username: username.trim().to_string(),
            password: Zeroizing::new(password),
            auth_mode,
        })
    }

    fn target_url(&self) -> Result<Url, SyncError> {
        let mut url = self.base_url.clone();
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| SyncError::InvalidConfig("invalid WebDAV base URL".to_string()))?;
            segs.pop_if_empty();
            for s in &self.relative_segments {
                segs.push(s);
            }
        }
        Ok(url)
    }

    fn parent_dir_urls(&self) -> Vec<Url> {
        if self.relative_segments.len() <= 1 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(self.relative_segments.len() - 1);
        for depth in 1..self.relative_segments.len() {
            let mut url = self.base_url.clone();
            let ok = if let Ok(mut segs) = url.path_segments_mut() {
                segs.pop_if_empty();
                for s in &self.relative_segments[..depth] {
                    segs.push(s);
                }
                segs.push("");
                true
            } else {
                false
            };
            if ok {
                out.push(url);
            }
        }
        out
    }

    fn auth_headers(&self) -> Result<HeaderMap, SyncError> {
        let mut headers = HeaderMap::new();
        match self.auth_mode {
            WebDavAuthMode::Basic => {
                if !self.username.is_empty() || !self.password.is_empty() {
                    let raw = format!("{}:{}", self.username, self.password.as_str());
                    let encoded = BASE64.encode(raw.as_bytes());
                    let val = HeaderValue::from_str(&format!("Basic {encoded}")).map_err(|_| {
                        SyncError::InvalidConfig("invalid WebDAV Basic credentials".to_string())
                    })?;
                    headers.insert(AUTHORIZATION, val);
                }
            }
            WebDavAuthMode::Bearer => {
                if !self.password.trim().is_empty() {
                    let val = HeaderValue::from_str(&format!("Bearer {}", self.password.trim()))
                        .map_err(|_| {
                            SyncError::InvalidConfig("invalid WebDAV Bearer token".to_string())
                        })?;
                    headers.insert(AUTHORIZATION, val);
                }
            }
        }
        Ok(headers)
    }
}

#[async_trait]
impl SyncProvider for WebDavProvider {
    async fn test_connection(&self) -> Result<String, SyncError> {
        let headers = self.auth_headers()?;
        let propfind =
            Method::from_bytes(b"PROPFIND").map_err(|e| SyncError::InvalidConfig(e.to_string()))?;

        let resp = self
            .client
            .request(propfind, self.base_url.clone())
            .headers(headers.clone())
            .header("Depth", "0")
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(SyncError::AuthFailed(
                "WebDAV authentication failed".to_string(),
            ));
        }
        if status.is_success() || status == StatusCode::MULTI_STATUS {
            return Ok(format!("Connected to WebDAV {}", self.base_url));
        }

        // Some minimal WebDAV servers respond 405 to PROPFIND on root; fall back to OPTIONS.
        if status == StatusCode::METHOD_NOT_ALLOWED {
            let opt = self
                .client
                .request(Method::OPTIONS, self.base_url.clone())
                .headers(headers)
                .send()
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?;
            if opt.status().is_success() {
                return Ok(format!("Connected to WebDAV {}", self.base_url));
            }
        }

        Err(SyncError::RemoteStatus {
            status: status.as_u16(),
            detail: resp.text().await.unwrap_or_default(),
        })
    }

    async fn fetch_envelope(&self) -> Result<Option<RemoteFetchResult>, SyncError> {
        let url = self.target_url()?;
        let headers = self.auth_headers()?;
        let resp = self
            .client
            .get(url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(SyncError::AuthFailed(
                "WebDAV authentication failed".to_string(),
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
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?
            .to_vec();
        Ok(Some(RemoteFetchResult {
            envelope_json: bytes,
            etag,
        }))
    }

    async fn put_envelope(&self, envelope_json: &[u8]) -> Result<RemotePutResult, SyncError> {
        let headers = self.auth_headers()?;

        // Ensure nested parent collections exist via RFC 4918 MKCOL.
        // Accept 201 Created (or 200/204) and 405 Method Not Allowed (collection already exists);
        // return actionable errors for auth denials, 409 conflicts, 5xx, and network failures.
        let mkcol =
            Method::from_bytes(b"MKCOL").map_err(|e| SyncError::InvalidConfig(e.to_string()))?;
        for parent_url in self.parent_dir_urls() {
            let mkcol_resp = self
                .client
                .request(mkcol.clone(), parent_url.clone())
                .headers(headers.clone())
                .send()
                .await
                .map_err(|e| {
                    SyncError::Network(format!("WebDAV MKCOL {parent_url} failed: {e}"))
                })?;
            let status = mkcol_resp.status();
            let detail = if status == StatusCode::CREATED
                || status == StatusCode::OK
                || status == StatusCode::NO_CONTENT
                || status == StatusCode::METHOD_NOT_ALLOWED
            {
                String::new()
            } else {
                mkcol_resp.text().await.unwrap_or_default()
            };
            classify_mkcol_response(&parent_url, status, &detail)?;
        }

        let url = self.target_url()?;
        let resp = self
            .client
            .put(url)
            .headers(headers)
            .header(CONTENT_TYPE, "application/json")
            .body(envelope_json.to_vec())
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(SyncError::AuthFailed(
                "WebDAV authentication failed".to_string(),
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
        Ok(RemotePutResult {
            etag,
            created_gist_id: None,
        })
    }
}

/// Validates an RFC 4918 `MKCOL` response status for a parent collection URL.
///
/// - `201 Created` (and `200`/`204`): collection created.
/// - `405 Method Not Allowed`: collection already exists (RFC 4918 §9.3.1).
/// - `401 Unauthorized` / `403 Forbidden`: returns [`SyncError::AuthFailed`].
/// - `409 Conflict` / `5xx` / other errors: returns [`SyncError::RemoteStatus`] with context.
pub(crate) fn classify_mkcol_response(
    parent_url: &Url,
    status: StatusCode,
    detail: &str,
) -> Result<(), SyncError> {
    if status == StatusCode::CREATED
        || status == StatusCode::OK
        || status == StatusCode::NO_CONTENT
        || status == StatusCode::METHOD_NOT_ALLOWED
    {
        return Ok(());
    }
    let trimmed = detail.trim();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        let msg = if trimmed.is_empty() {
            format!("WebDAV MKCOL denied ({status}) for {parent_url}")
        } else {
            format!("WebDAV MKCOL denied ({status}) for {parent_url}: {trimmed}")
        };
        return Err(SyncError::AuthFailed(msg));
    }
    if status == StatusCode::CONFLICT {
        let msg = if trimmed.is_empty() {
            format!("WebDAV MKCOL conflict (missing parent collection) for {parent_url}")
        } else {
            format!("WebDAV MKCOL conflict for {parent_url}: {trimmed}")
        };
        return Err(SyncError::RemoteStatus {
            status: status.as_u16(),
            detail: msg,
        });
    }
    let msg = if trimmed.is_empty() {
        format!("WebDAV MKCOL failed ({status}) for {parent_url}")
    } else {
        format!("WebDAV MKCOL failed ({status}) for {parent_url}: {trimmed}")
    };
    Err(SyncError::RemoteStatus {
        status: status.as_u16(),
        detail: msg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use std::collections::HashMap;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_webdav_server() -> (String, Arc<Mutex<HashMap<String, Vec<u8>>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
        let files_srv = Arc::clone(&files);

        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let store = Arc::clone(&files_srv);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 64 * 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or("");
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("/");
                    let body = req.split("\r\n\r\n").nth(1).unwrap_or("").as_bytes();

                    // Verify Basic auth header matches alice:secret.
                    let expected_auth = format!("Basic {}", BASE64.encode(b"alice:secret"));
                    let has_auth = req.lines().any(|l| {
                        l.eq_ignore_ascii_case(&format!("authorization: {expected_auth}"))
                    });
                    let (status, resp_body): (&str, Vec<u8>) = if has_auth {
                        match method {
                            "PROPFIND" => ("207 Multi-Status", b"<multistatus/>".to_vec()),
                            "MKCOL" => ("201 Created", Vec::new()),
                            "PUT" => {
                                store.lock().insert(path.to_string(), body.to_vec());
                                ("201 Created", Vec::new())
                            }
                            "GET" => {
                                let cached = store.lock().get(path).cloned();
                                match cached {
                                    Some(data) => ("200 OK", data),
                                    None => ("404 Not Found", Vec::new()),
                                }
                            }
                            _ => ("405 Method Not Allowed", Vec::new()),
                        }
                    } else {
                        ("401 Unauthorized", b"unauthorized".to_vec())
                    };

                    let header = format!(
                        "HTTP/1.1 {status}\r\nETag: \"dav-1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        resp_body.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(&resp_body).await;
                });
            }
        });

        (format!("http://{addr}/dav"), files)
    }

    #[tokio::test]
    async fn webdav_roundtrips_nested_path_with_basic_auth() {
        let (base_url, _files) = spawn_mock_webdav_server().await;
        let provider = WebDavProvider::new(
            &base_url,
            "pawsh/vault.json",
            "alice",
            "secret".to_string(),
            WebDavAuthMode::Basic,
            false,
        )
        .unwrap();

        provider.test_connection().await.unwrap();
        assert!(provider.fetch_envelope().await.unwrap().is_none());

        provider
            .put_envelope(br#"{"encrypted":true}"#)
            .await
            .unwrap();
        let fetched = provider.fetch_envelope().await.unwrap().expect("fetched");
        assert_eq!(fetched.envelope_json, br#"{"encrypted":true}"#);
        assert_eq!(fetched.etag.as_deref(), Some("\"dav-1\""));

        // Non-loopback HTTP MUST be rejected unless allow_insecure_http = true.
        assert!(
            WebDavProvider::new(
                "http://dav.example.com/remote.php/dav",
                "vault.json",
                "u",
                "p".to_string(),
                WebDavAuthMode::Basic,
                false,
            )
            .is_err()
        );
    }

    async fn spawn_mkcol_status_server(mkcol_status: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 32 * 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let method = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().next())
                        .unwrap_or("");
                    let (status, body) = match method {
                        "MKCOL" => (mkcol_status, format!("mkcol-{mkcol_status}")),
                        "PUT" => ("201 Created", String::new()),
                        _ => ("200 OK", String::new()),
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nETag: \"e1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                });
            }
        });
        format!("http://{addr}/dav")
    }

    #[tokio::test]
    async fn webdav_mkcol_accepts_201_and_405_and_surfaces_403_409_500_errors() {
        // 201 Created -> succeeds
        let base_201 = spawn_mkcol_status_server("201 Created").await;
        let p201 = WebDavProvider::new(
            &base_201,
            "pawsh/vault.json",
            "u",
            "p".into(),
            WebDavAuthMode::Basic,
            false,
        )
        .unwrap();
        p201.put_envelope(br#"{"ok":201}"#).await.expect("201 ok");

        // 405 Method Not Allowed (already exists) -> succeeds
        let base_405 = spawn_mkcol_status_server("405 Method Not Allowed").await;
        let p405 = WebDavProvider::new(
            &base_405,
            "pawsh/vault.json",
            "u",
            "p".into(),
            WebDavAuthMode::Basic,
            false,
        )
        .unwrap();
        p405.put_envelope(br#"{"ok":405}"#).await.expect("405 ok");

        // 403 Forbidden -> SyncError::AuthFailed
        let base_403 = spawn_mkcol_status_server("403 Forbidden").await;
        let p403 = WebDavProvider::new(
            &base_403,
            "pawsh/vault.json",
            "u",
            "p".into(),
            WebDavAuthMode::Basic,
            false,
        )
        .unwrap();
        assert!(matches!(
            p403.put_envelope(br#"{"ok":403}"#).await,
            Err(SyncError::AuthFailed(ref msg)) if msg.contains("403")
        ));

        // 409 Conflict -> SyncError::RemoteStatus { status: 409, .. }
        let base_409 = spawn_mkcol_status_server("409 Conflict").await;
        let p409 = WebDavProvider::new(
            &base_409,
            "pawsh/vault.json",
            "u",
            "p".into(),
            WebDavAuthMode::Basic,
            false,
        )
        .unwrap();
        assert!(matches!(
            p409.put_envelope(br#"{"ok":409}"#).await,
            Err(SyncError::RemoteStatus { status: 409, ref detail }) if detail.contains("conflict")
        ));

        // 500 Internal Server Error -> SyncError::RemoteStatus { status: 500, .. }
        let base_500 = spawn_mkcol_status_server("500 Internal Server Error").await;
        let p500 = WebDavProvider::new(
            &base_500,
            "pawsh/vault.json",
            "u",
            "p".into(),
            WebDavAuthMode::Basic,
            false,
        )
        .unwrap();
        assert!(matches!(
            p500.put_envelope(br#"{"ok":500}"#).await,
            Err(SyncError::RemoteStatus { status: 500, .. })
        ));
    }
}
