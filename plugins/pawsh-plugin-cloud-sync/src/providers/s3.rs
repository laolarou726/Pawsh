//! S3-compatible encrypted sync provider (AWS S3, Cloudflare R2, Backblaze B2, MinIO,
//! Aliyun OSS, Tencent COS, DigitalOcean Spaces) with pure-Rust **AWS Signature Version 4**.

use super::{
    RemoteFetchResult, RemotePutResult, SyncError, SyncProvider, build_http_client,
    parse_and_validate_url,
};
use async_trait::async_trait;
use jiff::Timestamp;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, ETAG, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Method, StatusCode, Url};
use ring::hmac::{HMAC_SHA256, Key, sign};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use zeroize::Zeroizing;

/// S3-compatible object storage provider authenticated via AWS Signature Version 4.
pub struct S3Provider {
    client: Client,
    endpoint: Url,
    region: String,
    bucket: String,
    object_key: String,
    access_key_id: String,
    secret_access_key: Zeroizing<String>,
    force_path_style: bool,
}

impl S3Provider {
    #[allow(
        clippy::too_many_arguments,
        reason = "S3 provider constructor accepts explicit endpoint, credentials, and TLS/path-style flags"
    )]
    pub fn new(
        endpoint: &str,
        region: &str,
        bucket: &str,
        object_key: &str,
        access_key_id: &str,
        secret_access_key: &str,
        force_path_style: bool,
        allow_insecure_http: bool,
    ) -> Result<Self, SyncError> {
        let parsed = parse_and_validate_url(endpoint, allow_insecure_http)?;
        let region_clean = region.trim();
        if region_clean.is_empty() {
            return Err(SyncError::InvalidConfig(
                "S3 region is required".to_string(),
            ));
        }
        let bucket_clean = bucket.trim();
        if bucket_clean.is_empty()
            || bucket_clean.contains('/')
            || bucket_clean.contains('\\')
            || bucket_clean.contains(' ')
        {
            return Err(SyncError::InvalidConfig(
                "invalid S3 bucket name".to_string(),
            ));
        }
        let key_clean = object_key.trim().trim_start_matches('/');
        if key_clean.is_empty() {
            return Err(SyncError::InvalidConfig(
                "S3 object key must not be empty".to_string(),
            ));
        }
        let access = access_key_id.trim().to_string();
        let secret = secret_access_key.trim().to_string();
        match (access.is_empty(), secret.is_empty()) {
            (true, true) => {
                return Err(SyncError::InvalidConfig(
                    "S3 Access Key ID and Secret Access Key are required".to_string(),
                ));
            }
            (true, false) => {
                return Err(SyncError::InvalidConfig(
                    "S3 Access Key ID is required".to_string(),
                ));
            }
            (false, true) => {
                return Err(SyncError::InvalidConfig(
                    "S3 Secret Access Key is required".to_string(),
                ));
            }
            (false, false) => {}
        }

        let client = build_http_client()?;
        Ok(Self {
            client,
            endpoint: parsed,
            region: region_clean.to_string(),
            bucket: bucket_clean.to_string(),
            object_key: key_clean.to_string(),
            access_key_id: access,
            secret_access_key: Zeroizing::new(secret),
            force_path_style,
        })
    }

    fn build_object_url(&self) -> Result<(Url, String, String), SyncError> {
        let mut url = self.endpoint.clone();
        let base_host = self
            .endpoint
            .host_str()
            .ok_or_else(|| SyncError::InvalidConfig("S3 endpoint missing host".to_string()))?;

        let canonical_uri = if self.force_path_style {
            let mut path = format!(
                "/{}/{}",
                uri_encode_segment(&self.bucket),
                uri_encode_path(&self.object_key)
            );
            // Collapse any accidental double slash while keeping leading '/'.
            while path.contains("//") {
                path = path.replace("//", "/");
            }
            url.set_path(&path);
            path
        } else {
            let vhost = format!("{}.{base_host}", self.bucket);
            url.set_host(Some(&vhost)).map_err(|_| {
                SyncError::InvalidConfig("failed to build virtual-hosted S3 URL".to_string())
            })?;
            let path = format!("/{}", uri_encode_path(&self.object_key));
            url.set_path(&path);
            path
        };

        let host_header = match url.port() {
            Some(port) => format!("{}:{port}", url.host_str().unwrap_or(base_host)),
            None => url.host_str().unwrap_or(base_host).to_string(),
        };

        Ok((url, host_header, canonical_uri))
    }

    fn signed_headers(
        &self,
        method: &str,
        host_header: &str,
        canonical_uri: &str,
        payload: &[u8],
        content_type: Option<&str>,
    ) -> Result<HeaderMap, SyncError> {
        let now = Timestamp::now();
        let amz_date = now.strftime("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.strftime("%Y%m%d").to_string();

        let mut extra: Vec<(&str, &str)> = Vec::new();
        if let Some(ct) = content_type {
            extra.push(("content-type", ct));
        }
        let sig = sign_aws_v4(
            method,
            canonical_uri,
            "",
            host_header,
            &self.region,
            "s3",
            &self.access_key_id,
            self.secret_access_key.as_str(),
            &amz_date,
            &date_stamp,
            payload,
            &extra,
        );

        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("x-amz-date"),
            HeaderValue::from_str(&amz_date)
                .map_err(|e| SyncError::InvalidConfig(e.to_string()))?,
        );
        headers.insert(
            HeaderName::from_static("x-amz-content-sha256"),
            HeaderValue::from_str(&sig.payload_hash)
                .map_err(|e| SyncError::InvalidConfig(e.to_string()))?,
        );
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&sig.authorization_header)
                .map_err(|e| SyncError::InvalidConfig(e.to_string()))?,
        );
        if let Some(ct) = content_type {
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_str(ct).map_err(|e| SyncError::InvalidConfig(e.to_string()))?,
            );
        }
        Ok(headers)
    }
}

#[async_trait]
impl SyncProvider for S3Provider {
    async fn test_connection(&self) -> Result<String, SyncError> {
        let (url, host, uri) = self.build_object_url()?;
        let headers = self.signed_headers("HEAD", &host, &uri, b"", None)?;
        let resp = self
            .client
            .request(Method::HEAD, url)
            .headers(headers)
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(SyncError::AuthFailed(
                "S3 rejected credentials or bucket permissions (403)".to_string(),
            ));
        }
        if status.is_success() || status == StatusCode::NOT_FOUND {
            return Ok(format!(
                "Connected to S3 bucket '{}' ({})",
                self.bucket, self.region
            ));
        }
        Err(SyncError::RemoteStatus {
            status: status.as_u16(),
            detail: resp.text().await.unwrap_or_default(),
        })
    }

    async fn fetch_envelope(&self) -> Result<Option<RemoteFetchResult>, SyncError> {
        let (url, host, uri) = self.build_object_url()?;
        let headers = self.signed_headers("GET", &host, &uri, b"", None)?;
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
                "S3 authentication failed".to_string(),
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
        let (url, host, uri) = self.build_object_url()?;
        let headers =
            self.signed_headers("PUT", &host, &uri, envelope_json, Some("application/json"))?;
        let resp = self
            .client
            .put(url)
            .headers(headers)
            .body(envelope_json.to_vec())
            .send()
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(SyncError::AuthFailed(
                "S3 authentication failed".to_string(),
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

/// Output of pure-Rust AWS Signature Version 4 computation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwsSigV4Output {
    pub payload_hash: String,
    pub signature: String,
    pub authorization_header: String,
}

/// Pure-Rust AWS Signature Version 4 signer using `ring::hmac::HMAC_SHA256` and `sha2::Sha256`.
#[allow(
    clippy::too_many_arguments,
    reason = "AWS SigV4 signing requires all canonical request, credential scope, timestamp, and header inputs"
)]
pub fn sign_aws_v4(
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    host: &str,
    region: &str,
    service: &str,
    access_key_id: &str,
    secret_access_key: &str,
    amz_date: &str,
    date_stamp: &str,
    payload: &[u8],
    extra_headers: &[(&str, &str)],
) -> AwsSigV4Output {
    let payload_hash = sha256_hex(payload);

    let mut header_pairs: Vec<(String, String)> = vec![
        ("host".to_string(), host.to_ascii_lowercase()),
        ("x-amz-content-sha256".to_string(), payload_hash.clone()),
        ("x-amz-date".to_string(), amz_date.to_string()),
    ];
    for &(k, v) in extra_headers {
        header_pairs.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
    }
    header_pairs.sort_by(|a, b| a.0.cmp(&b.0));

    let mut canonical_headers = String::new();
    let mut signed_headers = String::new();
    for (idx, (k, v)) in header_pairs.iter().enumerate() {
        if idx > 0 {
            signed_headers.push(';');
        }
        signed_headers.push_str(k);
        canonical_headers.push_str(k);
        canonical_headers.push(':');
        canonical_headers.push_str(v);
        canonical_headers.push('\n');
    }

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let canonical_request_hash = sha256_hex(canonical_request.as_bytes());
    let credential_scope = format!("{date_stamp}/{region}/{service}/aws4_request");
    let string_to_sign =
        format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{canonical_request_hash}");

    let k_secret = Zeroizing::new(format!("AWS4{secret_access_key}"));
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let sig_bytes = hmac_sha256(&k_signing, string_to_sign.as_bytes());
    let signature = hex::encode(sig_bytes);

    let authorization_header = format!(
        "AWS4-HMAC-SHA256 Credential={access_key_id}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );

    AwsSigV4Output {
        payload_hash,
        signature,
        authorization_header,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn hmac_sha256(key_bytes: &[u8], data: &[u8]) -> [u8; 32] {
    let key = Key::new(HMAC_SHA256, key_bytes);
    let tag = sign(&key, data);
    let mut out = [0u8; 32];
    out.copy_from_slice(tag.as_ref());
    out
}

fn uri_encode_path(path: &str) -> String {
    path.split('/')
        .map(uri_encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn uri_encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for &b in segment.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use std::collections::HashMap;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Verifies pure-Rust AWS SigV4 against the official AWS S3 GET Object reference test vector.
    /// Source: AWS S3 Signature Calculations for Authorization Header (Example: GET Object).
    #[test]
    fn aws_sigv4_matches_official_s3_get_object_reference_vector() {
        let out = sign_aws_v4(
            "GET",
            "/test.txt",
            "",
            "examplebucket.s3.amazonaws.com",
            "us-east-1",
            "s3",
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "20130524T000000Z",
            "20130524",
            b"",
            &[("Range", "bytes=0-9")],
        );
        assert_eq!(
            out.payload_hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            out.signature,
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        assert!(
            out.authorization_header
                .contains("Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request")
        );
    }

    async fn spawn_mock_s3_server() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let objects: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));

        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let store = Arc::clone(&objects);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 64 * 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or("");
                    let mut parts = first.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("/");
                    let body = req.split("\r\n\r\n").nth(1).unwrap_or("").as_bytes();

                    let has_sigv4 = req.lines().any(|l| {
                        l.to_ascii_lowercase()
                            .starts_with("authorization: aws4-hmac-sha256 ")
                    });
                    let (status, resp_body): (&str, Vec<u8>) = if has_sigv4 {
                        match method {
                            "HEAD" => ("404 Not Found", Vec::new()),
                            "PUT" => {
                                store.lock().insert(path.to_string(), body.to_vec());
                                ("200 OK", Vec::new())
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
                        ("403 Forbidden", b"missing sigv4".to_vec())
                    };

                    let header = format!(
                        "HTTP/1.1 {status}\r\nETag: \"s3-etag-1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        resp_body.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    if method != "HEAD" {
                        let _ = stream.write_all(&resp_body).await;
                    }
                });
            }
        });

        format!("http://{addr}")
    }

    #[tokio::test]
    async fn s3_provider_signs_and_roundtrips_object_via_loopback() {
        let endpoint = spawn_mock_s3_server().await;
        let provider = S3Provider::new(
            &endpoint,
            "auto",
            "pawsh-sync",
            "profiles/vault.json",
            "AKIAEXAMPLE",
            "SECRETEXAMPLE",
            true,
            false,
        )
        .unwrap();

        let msg = provider.test_connection().await.unwrap();
        assert!(msg.contains("pawsh-sync"));
        assert!(provider.fetch_envelope().await.unwrap().is_none());

        provider.put_envelope(br#"{"s3":"ok"}"#).await.unwrap();
        let fetched = provider.fetch_envelope().await.unwrap().expect("s3 object");
        assert_eq!(fetched.envelope_json, br#"{"s3":"ok"}"#);
        assert_eq!(fetched.etag.as_deref(), Some("\"s3-etag-1\""));
    }
}
