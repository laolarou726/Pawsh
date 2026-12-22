//! Pure-Rust TCP, HTTP CONNECT (RFC 9110 §9.3.6), and SOCKS5 (RFC 1928 / RFC 1929)
//! proxy dialer producing a zero-overhead unified [`SshByteStream`] for `russh::client::connect_stream`.

use crate::credentials::SecretString;
use crate::types::{ProxyConfig, ProxyKind};
use pawsh_core::TransportError;
use russh::ChannelStream;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;

/// Hard cap on HTTP CONNECT response headers to guard against malicious/runaway proxies.
const MAX_HTTP_CONNECT_HEADER_BYTES: usize = 16 * 1024;

/// Wrapper preserving any trailing bytes read past the HTTP CONNECT `\r\n\r\n` delimiter
/// (e.g. a server's `SSH-2.0-...` identification banner coalesced into the same TCP segment).
pub struct PrefixedStream<S> {
    prefix: Vec<u8>,
    offset: usize,
    inner: S,
}

impl<S> PrefixedStream<S> {
    pub fn new(prefix: Vec<u8>, inner: S) -> Self {
        Self {
            prefix,
            offset: 0,
            inner,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for PrefixedStream<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.offset < self.prefix.len() {
            let remaining = &self.prefix[self.offset..];
            let to_copy = remaining.len().min(buf.remaining());
            buf.put_slice(&remaining[..to_copy]);
            self.offset += to_copy;
            if self.offset == self.prefix.len() {
                self.prefix.clear();
                self.prefix.shrink_to_fit();
                self.offset = 0;
            }
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for PrefixedStream<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Zero-dynamic-dispatch unified byte stream fed into `russh::client::connect_stream`.
pub enum SshByteStream {
    Tcp(TcpStream),
    PrefixedTcp(PrefixedStream<TcpStream>),
    Channel(ChannelStream<russh::client::Msg>),
    ProxyCommand(Box<crate::transport::proxy_command::ProxyCommandStream>),
}

impl AsyncRead for SshByteStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Tcp(s) => Pin::new(s).poll_read(cx, buf),
            Self::PrefixedTcp(s) => Pin::new(s).poll_read(cx, buf),
            Self::Channel(s) => Pin::new(s).poll_read(cx, buf),
            Self::ProxyCommand(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for SshByteStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match &mut *self {
            Self::Tcp(s) => Pin::new(s).poll_write(cx, buf),
            Self::PrefixedTcp(s) => Pin::new(s).poll_write(cx, buf),
            Self::Channel(s) => Pin::new(s).poll_write(cx, buf),
            Self::ProxyCommand(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Tcp(s) => Pin::new(s).poll_flush(cx),
            Self::PrefixedTcp(s) => Pin::new(s).poll_flush(cx),
            Self::Channel(s) => Pin::new(s).poll_flush(cx),
            Self::ProxyCommand(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut *self {
            Self::Tcp(s) => Pin::new(s).poll_shutdown(cx),
            Self::PrefixedTcp(s) => Pin::new(s).poll_shutdown(cx),
            Self::Channel(s) => Pin::new(s).poll_shutdown(cx),
            Self::ProxyCommand(s) => Pin::new(s).poll_shutdown(cx),
        }
    }
}

/// Formats `host:port`, bracketing raw IPv6 literals automatically.
pub(crate) fn format_socket_addr(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Connects a raw TCP stream with a bounded timeout and `TCP_NODELAY`.
pub async fn dial_tcp_raw(
    host: &str,
    port: u16,
    timeout: Duration,
) -> Result<TcpStream, TransportError> {
    let addr = format_socket_addr(host, port);
    let stream = tokio::time::timeout(timeout, TcpStream::connect(&addr))
        .await
        .map_err(|_| {
            TransportError::ConnectionFailed(format!(
                "connection to {addr} timed out after {}s",
                timeout.as_secs()
            ))
        })?
        .map_err(|err| {
            TransportError::ConnectionFailed(format!("failed to connect to {addr}: {err}"))
        })?;
    let _ = stream.set_nodelay(true);
    Ok(stream)
}

/// Connects to `target_host:target_port`, optionally routing through an HTTP CONNECT or SOCKS5 proxy.
pub async fn dial_with_proxy(
    target_host: &str,
    target_port: u16,
    proxy: Option<&ProxyConfig>,
    proxy_password: Option<&SecretString>,
    timeout: Duration,
) -> Result<SshByteStream, TransportError> {
    let Some(proxy_cfg) = proxy else {
        let tcp = dial_tcp_raw(target_host, target_port, timeout).await?;
        return Ok(SshByteStream::Tcp(tcp));
    };

    if proxy_cfg.host.trim().is_empty() || proxy_cfg.port == 0 {
        return Err(TransportError::ConnectionFailed(
            "invalid proxy configuration: host and port are required".to_string(),
        ));
    }

    let tcp = dial_tcp_raw(&proxy_cfg.host, proxy_cfg.port, timeout).await?;
    let creds = proxy_cfg
        .username
        .as_deref()
        .filter(|u| !u.is_empty())
        .map(|u| (u, proxy_password.map_or("", SecretString::expose)));

    match proxy_cfg.kind {
        ProxyKind::HttpConnect => {
            let prefixed = tokio::time::timeout(
                timeout,
                handshake_http_connect(tcp, target_host, target_port, creds),
            )
            .await
            .map_err(|_| {
                TransportError::ConnectionFailed(format!(
                    "HTTP CONNECT proxy handshake timed out after {}s",
                    timeout.as_secs()
                ))
            })??;
            Ok(SshByteStream::PrefixedTcp(prefixed))
        }
        ProxyKind::Socks5 => {
            let stream = tokio::time::timeout(
                timeout,
                handshake_socks5(tcp, target_host, target_port, creds),
            )
            .await
            .map_err(|_| {
                TransportError::ConnectionFailed(format!(
                    "SOCKS5 proxy handshake timed out after {}s",
                    timeout.as_secs()
                ))
            })??;
            Ok(SshByteStream::Tcp(stream))
        }
    }
}

/// Executes an HTTP CONNECT (RFC 9110 §9.3.6) handshake over `stream`.
pub async fn handshake_http_connect<S>(
    mut stream: S,
    target_host: &str,
    target_port: u16,
    credentials: Option<(&str, &str)>,
) -> Result<PrefixedStream<S>, TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let authority = format_socket_addr(target_host, target_port);
    let mut req = format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: Keep-Alive\r\n"
    );
    if let Some((user, pass)) = credentials {
        let token = base64_encode(format!("{user}:{pass}").as_bytes());
        let _ = std::fmt::Write::write_fmt(
            &mut req,
            format_args!("Proxy-Authorization: Basic {token}\r\n"),
        );
    }
    req.push_str("\r\n");

    stream.write_all(req.as_bytes()).await.map_err(|e| {
        TransportError::ConnectionFailed(format!("HTTP CONNECT request write failed: {e}"))
    })?;
    stream.flush().await.map_err(|e| {
        TransportError::ConnectionFailed(format!("HTTP CONNECT request flush failed: {e}"))
    })?;

    let mut buf = Vec::with_capacity(512);
    let mut tmp = [0u8; 512];
    let header_end = loop {
        if let Some(pos) = find_crlf_crlf(&buf) {
            break pos;
        }
        if buf.len() >= MAX_HTTP_CONNECT_HEADER_BYTES {
            return Err(TransportError::ConnectionFailed(
                "HTTP CONNECT proxy response headers exceeded 16 KiB limit".to_string(),
            ));
        }
        let n = stream.read(&mut tmp).await.map_err(|e| {
            TransportError::ConnectionFailed(format!("HTTP CONNECT response read failed: {e}"))
        })?;
        if n == 0 {
            return Err(TransportError::ConnectionFailed(
                "HTTP CONNECT proxy closed connection before completing handshake".to_string(),
            ));
        }
        let allowed = (MAX_HTTP_CONNECT_HEADER_BYTES - buf.len()).min(n);
        buf.extend_from_slice(&tmp[..allowed]);
    };

    let header_bytes = &buf[..header_end];
    let leftover = buf[header_end + 4..].to_vec();

    let header_str = std::str::from_utf8(header_bytes).map_err(|_| {
        TransportError::ConnectionFailed(
            "HTTP CONNECT proxy returned non-UTF-8 headers".to_string(),
        )
    })?;
    let status_line = header_str.lines().next().unwrap_or("");
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    let code_str = parts.next().unwrap_or("");
    let code = code_str.parse::<u16>().unwrap_or(0);

    if !version.starts_with("HTTP/1.") || !(200..300).contains(&code) {
        if code == 407 {
            return Err(TransportError::AuthFailed(format!(
                "HTTP proxy authentication required ({status_line})"
            )));
        }
        return Err(TransportError::ConnectionFailed(format!(
            "HTTP CONNECT proxy rejected tunnel to {authority}: {status_line}"
        )));
    }

    Ok(PrefixedStream::new(leftover, stream))
}

/// Executes a SOCKS5 (RFC 1928 + RFC 1929 username/password auth) client handshake over `stream`.
pub async fn handshake_socks5<S>(
    mut stream: S,
    target_host: &str,
    target_port: u16,
    credentials: Option<(&str, &str)>,
) -> Result<S, TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // 1. Greeting
    if credentials.is_some() {
        stream.write_all(&[0x05, 0x02, 0x00, 0x02]).await?;
    } else {
        stream.write_all(&[0x05, 0x01, 0x00]).await?;
    }
    stream.flush().await?;

    let mut choice = [0u8; 2];
    stream.read_exact(&mut choice).await.map_err(|e| {
        TransportError::ConnectionFailed(format!("SOCKS5 greeting reply failed: {e}"))
    })?;
    if choice[0] != 0x05 {
        return Err(TransportError::ConnectionFailed(format!(
            "SOCKS5 proxy returned unexpected version {}",
            choice[0]
        )));
    }

    match choice[1] {
        0x00 => {}
        0x02 => {
            let (user, pass) = credentials.ok_or_else(|| {
                TransportError::AuthFailed("SOCKS5 proxy requires username/password".to_string())
            })?;
            let u_bytes = user.as_bytes();
            let p_bytes = pass.as_bytes();
            let (Ok(u_len), Ok(p_len)) = (u8::try_from(u_bytes.len()), u8::try_from(p_bytes.len()))
            else {
                return Err(TransportError::AuthFailed(
                    "SOCKS5 username/password exceeds 255-byte RFC 1929 limit".to_string(),
                ));
            };
            let mut auth_msg = Vec::with_capacity(3 + u_bytes.len() + p_bytes.len());
            auth_msg.push(0x01); // RFC 1929 subnegotiation version
            auth_msg.push(u_len);
            auth_msg.extend_from_slice(u_bytes);
            auth_msg.push(p_len);
            auth_msg.extend_from_slice(p_bytes);
            stream.write_all(&auth_msg).await?;
            stream.flush().await?;

            let mut auth_resp = [0u8; 2];
            stream.read_exact(&mut auth_resp).await?;
            if auth_resp[0] != 0x01 || auth_resp[1] != 0x00 {
                return Err(TransportError::AuthFailed(
                    "SOCKS5 proxy rejected username/password credentials".to_string(),
                ));
            }
        }
        0xFF => {
            return Err(TransportError::AuthFailed(
                "SOCKS5 proxy rejected all offered authentication methods".to_string(),
            ));
        }
        other => {
            return Err(TransportError::ConnectionFailed(format!(
                "SOCKS5 proxy selected unsupported auth method 0x{other:02x}"
            )));
        }
    }

    // 2. CONNECT request
    let mut req = Vec::with_capacity(6 + target_host.len());
    req.extend_from_slice(&[0x05, 0x01, 0x00]);
    if let Ok(ip) = target_host.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                req.push(0x01);
                req.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                req.push(0x04);
                req.extend_from_slice(&v6.octets());
            }
        }
    } else {
        let host_bytes = target_host.as_bytes();
        let Some(host_len) = u8::try_from(host_bytes.len()).ok().filter(|&n| n > 0) else {
            return Err(TransportError::ConnectionFailed(format!(
                "invalid SOCKS5 target domain length: {}",
                host_bytes.len()
            )));
        };
        req.push(0x03);
        req.push(host_len);
        req.extend_from_slice(host_bytes);
    }
    req.extend_from_slice(&target_port.to_be_bytes());
    stream.write_all(&req).await?;
    stream.flush().await?;

    // 3. CONNECT reply
    let mut rep_head = [0u8; 4];
    stream.read_exact(&mut rep_head).await?;
    if rep_head[0] != 0x05 {
        return Err(TransportError::ConnectionFailed(format!(
            "SOCKS5 connect reply had invalid version {}",
            rep_head[0]
        )));
    }
    if rep_head[1] != 0x00 {
        return Err(TransportError::ConnectionFailed(format!(
            "SOCKS5 proxy failed to connect to {target_host}:{target_port}: {}",
            socks5_reply_desc(rep_head[1])
        )));
    }
    // Drain BND.ADDR + BND.PORT
    match rep_head[3] {
        0x01 => {
            let mut skip = [0u8; 6];
            stream.read_exact(&mut skip).await?;
        }
        0x03 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len).await?;
            let mut skip = vec![0u8; len[0] as usize + 2];
            stream.read_exact(&mut skip).await?;
        }
        0x04 => {
            let mut skip = [0u8; 18];
            stream.read_exact(&mut skip).await?;
        }
        atyp => {
            return Err(TransportError::ConnectionFailed(format!(
                "SOCKS5 proxy returned unsupported bind address type 0x{atyp:02x}"
            )));
        }
    }

    Ok(stream)
}

fn find_crlf_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn socks5_reply_desc(code: u8) -> &'static str {
    match code {
        0x01 => "general SOCKS server failure",
        0x02 => "connection not allowed by ruleset",
        0x03 => "network unreachable",
        0x04 => "host unreachable",
        0x05 => "connection refused",
        0x06 => "TTL expired",
        0x07 => "command not supported",
        0x08 => "address type not supported",
        _ => "unknown SOCKS5 error",
    }
}

/// Minimal RFC 4648 standard Base64 encoder (zero extra crate dependencies).
fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4648_base64_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"user:pass"), "dXNlcjpwYXNz");
    }

    #[tokio::test]
    async fn http_connect_preserves_coalesced_ssh_banner_bytes() {
        let (mut proxy, client) = tokio::io::duplex(1024);
        let srv = tokio::spawn(async move {
            let mut buf = vec![0u8; 512];
            let n = proxy.read(&mut buf).await.unwrap();
            let req = std::str::from_utf8(&buf[..n]).unwrap();
            assert!(req.starts_with("CONNECT target.internal:22 HTTP/1.1\r\n"));
            assert!(req.contains("Proxy-Authorization: Basic dXNlcjpwYXNz\r\n"));
            // Coalesce HTTP 200 and the upstream SSH banner into a single write!
            proxy
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\nSSH-2.0-OpenSSH_9.6\r\n")
                .await
                .unwrap();
        });

        let mut stream =
            handshake_http_connect(client, "target.internal", 22, Some(("user", "pass")))
                .await
                .unwrap();
        let mut banner = [0u8; 21];
        stream.read_exact(&mut banner).await.unwrap();
        assert_eq!(&banner, b"SSH-2.0-OpenSSH_9.6\r\n");
        srv.await.unwrap();
    }

    #[tokio::test]
    async fn socks5_client_with_rfc1929_auth_and_domain() {
        let (mut proxy, client) = tokio::io::duplex(1024);
        let srv = tokio::spawn(async move {
            let mut g = [0u8; 4];
            proxy.read_exact(&mut g).await.unwrap();
            assert_eq!(g, [0x05, 0x02, 0x00, 0x02]);
            proxy.write_all(&[0x05, 0x02]).await.unwrap();

            // RFC 1929 auth
            let mut a_hdr = [0u8; 2];
            proxy.read_exact(&mut a_hdr).await.unwrap();
            assert_eq!(a_hdr[0], 0x01);
            let mut user = vec![0u8; a_hdr[1] as usize];
            proxy.read_exact(&mut user).await.unwrap();
            let mut plen = [0u8; 1];
            proxy.read_exact(&mut plen).await.unwrap();
            let mut pass = vec![0u8; plen[0] as usize];
            proxy.read_exact(&mut pass).await.unwrap();
            assert_eq!(user, b"alice");
            assert_eq!(pass, b"secret");
            proxy.write_all(&[0x01, 0x00]).await.unwrap();

            // CONNECT request
            let mut req_head = [0u8; 5];
            proxy.read_exact(&mut req_head).await.unwrap();
            assert_eq!(&req_head[..4], &[0x05, 0x01, 0x00, 0x03]);
            let mut domain = vec![0u8; req_head[4] as usize];
            proxy.read_exact(&mut domain).await.unwrap();
            let mut port = [0u8; 2];
            proxy.read_exact(&mut port).await.unwrap();
            assert_eq!(domain, b"db.internal");
            assert_eq!(u16::from_be_bytes(port), 2222);

            proxy
                .write_all(&[0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 0])
                .await
                .unwrap();
            proxy.write_all(b"OK").await.unwrap();
        });

        let mut stream = handshake_socks5(client, "db.internal", 2222, Some(("alice", "secret")))
            .await
            .unwrap();
        let mut ok = [0u8; 2];
        stream.read_exact(&mut ok).await.unwrap();
        assert_eq!(&ok, b"OK");
        srv.await.unwrap();
    }
}
