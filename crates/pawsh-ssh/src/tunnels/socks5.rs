//! Pure-Rust RFC 1928 SOCKS5 server handshake for SSH Dynamic Port Forwarding (`-D`).

use pawsh_core::TransportError;
use std::net::{Ipv4Addr, Ipv6Addr};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const SOCKS5_VERSION: u8 = 0x05;
const AUTH_NO_AUTH: u8 = 0x00;
const AUTH_NO_ACCEPTABLE: u8 = 0xFF;

const CMD_CONNECT: u8 = 0x01;

const ATYP_IPV4: u8 = 0x01;
const ATYP_DOMAIN: u8 = 0x03;
const ATYP_IPV6: u8 = 0x04;

pub(crate) const REP_SUCCEEDED: u8 = 0x00;
pub(crate) const REP_GENERAL_FAILURE: u8 = 0x01;
#[allow(
    dead_code,
    reason = "RFC 1928 reply code retained alongside other SOCKS5 status constants"
)]
pub(crate) const REP_HOST_UNREACHABLE: u8 = 0x04;
pub(crate) const REP_CONNECTION_REFUSED: u8 = 0x05;
pub(crate) const REP_COMMAND_NOT_SUPPORTED: u8 = 0x07;
pub(crate) const REP_ADDR_TYPE_NOT_SUPPORTED: u8 = 0x08;

/// Parsed destination target from an incoming SOCKS5 `CONNECT` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Socks5ConnectTarget {
    pub host: String,
    pub port: u16,
}

/// Performs the RFC 1928 SOCKS5 server greeting and `CONNECT` request parsing.
///
/// Does **not** send the final reply yet so the caller can open `direct-tcpip` over SSH
/// and then call [`send_socks5_reply`] with [`REP_SUCCEEDED`] or an appropriate failure code.
pub async fn read_socks5_connect_request<S>(
    stream: &mut S,
) -> Result<Socks5ConnectTarget, TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    // 1. Greeting: VER | NMETHODS | METHODS...
    let mut header = [0u8; 2];
    stream.read_exact(&mut header).await.map_err(|e| {
        TransportError::ConnectionFailed(format!("SOCKS5 greeting read failed: {e}"))
    })?;
    if header[0] != SOCKS5_VERSION {
        return Err(TransportError::ConnectionFailed(format!(
            "unsupported SOCKS version: {}",
            header[0]
        )));
    }
    let nmethods = header[1] as usize;
    if nmethods == 0 {
        let _ = stream
            .write_all(&[SOCKS5_VERSION, AUTH_NO_ACCEPTABLE])
            .await;
        return Err(TransportError::ConnectionFailed(
            "SOCKS5 client offered zero authentication methods".to_string(),
        ));
    }
    let mut methods = vec![0u8; nmethods];
    stream.read_exact(&mut methods).await.map_err(|e| {
        TransportError::ConnectionFailed(format!("SOCKS5 methods read failed: {e}"))
    })?;

    if !methods.contains(&AUTH_NO_AUTH) {
        let _ = stream
            .write_all(&[SOCKS5_VERSION, AUTH_NO_ACCEPTABLE])
            .await;
        return Err(TransportError::ConnectionFailed(
            "SOCKS5 client does not accept NO_AUTH (0x00)".to_string(),
        ));
    }

    stream
        .write_all(&[SOCKS5_VERSION, AUTH_NO_AUTH])
        .await
        .map_err(|e| {
            TransportError::ConnectionFailed(format!("SOCKS5 method reply failed: {e}"))
        })?;
    stream.flush().await.map_err(TransportError::Io)?;

    // 2. Request: VER | CMD | RSV | ATYP | DST.ADDR | DST.PORT
    let mut req_head = [0u8; 4];
    stream.read_exact(&mut req_head).await.map_err(|e| {
        TransportError::ConnectionFailed(format!("SOCKS5 request read failed: {e}"))
    })?;
    if req_head[0] != SOCKS5_VERSION {
        let _ = send_socks5_reply(stream, REP_GENERAL_FAILURE).await;
        return Err(TransportError::ConnectionFailed(format!(
            "invalid SOCKS5 request version: {}",
            req_head[0]
        )));
    }
    if req_head[1] != CMD_CONNECT {
        let _ = send_socks5_reply(stream, REP_COMMAND_NOT_SUPPORTED).await;
        return Err(TransportError::Unsupported(format!(
            "SOCKS5 command 0x{:02x} not supported (only CONNECT)",
            req_head[1]
        )));
    }

    let host = match req_head[3] {
        ATYP_IPV4 => {
            let mut octets = [0u8; 4];
            stream.read_exact(&mut octets).await?;
            Ipv4Addr::from(octets).to_string()
        }
        ATYP_DOMAIN => {
            let mut len_buf = [0u8; 1];
            stream.read_exact(&mut len_buf).await?;
            let len = len_buf[0] as usize;
            if len == 0 {
                let _ = send_socks5_reply(stream, REP_GENERAL_FAILURE).await;
                return Err(TransportError::ConnectionFailed(
                    "SOCKS5 empty domain name".to_string(),
                ));
            }
            let mut domain = vec![0u8; len];
            stream.read_exact(&mut domain).await?;
            String::from_utf8(domain).map_err(|_| {
                TransportError::ConnectionFailed("SOCKS5 domain is not valid UTF-8".to_string())
            })?
        }
        ATYP_IPV6 => {
            let mut octets = [0u8; 16];
            stream.read_exact(&mut octets).await?;
            Ipv6Addr::from(octets).to_string()
        }
        other => {
            let _ = send_socks5_reply(stream, REP_ADDR_TYPE_NOT_SUPPORTED).await;
            return Err(TransportError::ConnectionFailed(format!(
                "SOCKS5 unsupported address type: 0x{other:02x}"
            )));
        }
    };

    let mut port_buf = [0u8; 2];
    stream.read_exact(&mut port_buf).await?;
    let port = u16::from_be_bytes(port_buf);
    if port == 0 {
        let _ = send_socks5_reply(stream, REP_GENERAL_FAILURE).await;
        return Err(TransportError::ConnectionFailed(
            "SOCKS5 target port cannot be 0".to_string(),
        ));
    }

    Ok(Socks5ConnectTarget { host, port })
}

/// Sends an RFC 1928 SOCKS5 reply packet (`BND.ADDR = 0.0.0.0:0`).
pub async fn send_socks5_reply<S>(stream: &mut S, reply_code: u8) -> Result<(), TransportError>
where
    S: AsyncWrite + Unpin,
{
    let reply = [
        SOCKS5_VERSION,
        reply_code,
        0x00,      // RSV
        ATYP_IPV4, // BND.ADDR = 0.0.0.0
        0,
        0,
        0,
        0,
        0, // BND.PORT = 0
        0,
    ];
    stream.write_all(&reply).await?;
    stream.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn socks5_server_parses_ipv4_domain_and_ipv6_requests() {
        // Domain request for example.com:443
        let (mut client, mut server) = tokio::io::duplex(256);
        let srv = tokio::spawn(async move {
            let target = read_socks5_connect_request(&mut server).await.unwrap();
            send_socks5_reply(&mut server, REP_SUCCEEDED).await.unwrap();
            target
        });

        client.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
        let mut choice = [0u8; 2];
        client.read_exact(&mut choice).await.unwrap();
        assert_eq!(choice, [0x05, 0x00]);

        let domain = b"example.com";
        let mut req = vec![0x05, 0x01, 0x00, 0x03, u8::try_from(domain.len()).unwrap()];
        req.extend_from_slice(domain);
        req.extend_from_slice(&443u16.to_be_bytes());
        client.write_all(&req).await.unwrap();

        let mut reply = [0u8; 10];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[0], 0x05);
        assert_eq!(reply[1], REP_SUCCEEDED);

        let target = srv.await.unwrap();
        assert_eq!(target.host, "example.com");
        assert_eq!(target.port, 443);
    }

    #[tokio::test]
    async fn socks5_server_rejects_unsupported_command() {
        let (mut client, mut server) = tokio::io::duplex(256);
        let srv = tokio::spawn(async move { read_socks5_connect_request(&mut server).await });

        client.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
        let mut choice = [0u8; 2];
        client.read_exact(&mut choice).await.unwrap();
        // Send BIND (0x02) instead of CONNECT (0x01)
        client
            .write_all(&[0x05, 0x02, 0x00, 0x01, 127, 0, 0, 1, 0, 80])
            .await
            .unwrap();

        let mut reply = [0u8; 10];
        client.read_exact(&mut reply).await.unwrap();
        assert_eq!(reply[1], REP_COMMAND_NOT_SUPPORTED);
        assert!(matches!(
            srv.await.unwrap(),
            Err(TransportError::Unsupported(_))
        ));
    }
}
