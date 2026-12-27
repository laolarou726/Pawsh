use super::*;
use pawsh_ssh::credentials::InMemoryCredentialStore;
use tokio::net::TcpListener;

#[test]
fn tsgu_packet_codec_roundtrips_full_protocol_surface() {
    for pkt in [
        TsguPacket::HandshakeRequest {
            ver_major: 1,
            ver_minor: 0,
            client_version: 0,
            extended_auth: HTTP_EXTENDED_AUTH_NONE,
        },
        TsguPacket::HandshakeResponse {
            error_code: 0,
            ver_major: 1,
            ver_minor: 0,
            server_version: 1,
            extended_auth: HTTP_EXTENDED_AUTH_NONE,
        },
        TsguPacket::TunnelCreate {
            caps_flags: HTTP_CAPABILITY_IDLE_TIMEOUT | HTTP_CAPABILITY_REAUTH,
            fields_present: 0,
        },
        TsguPacket::TunnelResponse {
            server_version: 1,
            status_code: 0,
            fields_present: HTTP_TUNNEL_RESPONSE_FIELD_TUNNEL_ID | HTTP_TUNNEL_RESPONSE_FIELD_CAPS,
            tunnel_id: Some(42),
            caps_flags: Some(HTTP_CAPABILITY_IDLE_TIMEOUT),
        },
        TsguPacket::TunnelAuthorize {
            client_name: "PAWSH-MAC".to_string(),
        },
        TsguPacket::TunnelAuthResponse {
            error_code: 0,
            fields_present: HTTP_TUNNEL_AUTH_RESPONSE_FIELD_IDLE_TIMEOUT,
            redir_flags: None,
            idle_timeout: Some(60),
        },
        TsguPacket::ChannelCreate {
            target_host: "win11.corp.internal".to_string(),
            target_port: 3389,
            protocol: TSGU_PROTOCOL_RDP,
        },
        TsguPacket::ChannelResponse {
            error_code: 0,
            fields_present: HTTP_CHANNEL_RESPONSE_FIELD_CHANNELID,
            channel_id: Some(7),
        },
        TsguPacket::Data(b"X224-connection-request-bytes".to_vec()),
        TsguPacket::KeepAlive,
        TsguPacket::CloseChannel { status_code: 0 },
    ] {
        assert_eq!(TsguPacket::decode(&pkt.encode()).unwrap(), pkt);
    }
}

#[test]
fn http_rdg_in_out_request_framing_and_response_parser() {
    let cid = format_rdg_connection_id(Uuid::nil());
    assert_eq!(cid, "{00000000-0000-0000-0000-000000000000}");
    let auth =
        build_basic_auth_header(Some("CORP"), "alice", &SecretString::new("GwSecret!23")).unwrap();
    let out_raw = build_rdg_out_request("rdg.example.com", 443, &cid, Some(&auth));
    let out = std::str::from_utf8(&out_raw).unwrap();
    assert!(
        out.starts_with("RDG_OUT_DATA /remoteDesktopGateway/ HTTP/1.1\r\n")
            && out.contains("Host: rdg.example.com\r\n")
            && out.contains("Authorization: Basic ")
    );
    let in_raw = build_rdg_in_request("rdg.example.com", 8443, &cid, Some(&auth));
    let in_req = std::str::from_utf8(&in_raw).unwrap();
    assert!(
        in_req.starts_with("RDG_IN_DATA /remoteDesktopGateway/ HTTP/1.1\r\n")
            && in_req.contains("Host: rdg.example.com:8443\r\n")
    );
    assert_eq!(
        parse_http_response_head(b"HTTP/1.1 200 OK\r\nServer: IIS")
            .unwrap()
            .0,
        200
    );
    assert_eq!(
        parse_http_response_head(b"HTTP/1.1 401 Unauthorized")
            .unwrap()
            .0,
        401
    );
}

#[test]
fn gateway_config_validation_bypass_and_zero_secret_in_toml_and_debug() {
    let mut cfg = RdpGatewayConfig {
        enabled: true,
        host: " ".to_string(),
        port: 443,
        username: Some("gwuser".to_string()),
        domain: Some("CORP".to_string()),
        use_same_credentials: false,
        bypass_for_local: true,
    };
    assert!(cfg.validate().is_err());
    cfg.host = "rdg.corp.example.com".to_string();
    cfg.normalize();
    cfg.validate().unwrap();
    assert!(
        cfg.should_bypass("127.0.0.1")
            && cfg.should_bypass("10.0.1.5")
            && cfg.should_bypass("workstation.local")
            && cfg.should_bypass("intranetbox")
    );
    assert!(
        !cfg.should_bypass("prod.corp.example.com") && cfg.is_active_for("prod.corp.example.com")
    );
    assert!(!toml::to_string(&cfg).unwrap().contains("password"));
    let params = RdgConnectParams {
        gateway_host: cfg.host,
        gateway_port: cfg.port,
        target_host: "prod.corp.example.com".to_string(),
        target_port: 3389,
        client_name: "pawsh".to_string(),
        username: "gwuser".to_string(),
        domain: Some("CORP".to_string()),
        password: SecretString::new("TopSecretGatewayPwd!"),
        connect_timeout: Duration::from_secs(5),
    };
    let dbg = format!("{params:?}");
    assert!(!dbg.contains("TopSecretGatewayPwd!") && dbg.contains("<redacted>"));
}

#[tokio::test]
async fn gateway_keychain_vault_isolates_rdg_namespace() {
    let mem = Arc::new(InMemoryCredentialStore::new());
    let vault = RdgCredentialVault::with_store(Arc::clone(&mem) as Arc<dyn CredentialStore>);
    let (h, p, u) = ("rdg.corp.example.com", 443, "alice");
    assert!(!vault.has_password(h, p, u).await.unwrap());
    vault
        .store_password(h, p, u, &SecretString::new("GwKeychainSecret!99"))
        .await
        .unwrap();
    assert_eq!(
        vault
            .get_password(h, p, u, false)
            .await
            .unwrap()
            .unwrap()
            .expose(),
        "GwKeychainSecret!99"
    );
    assert!(
        !mem.has(&CredentialKey::proxy_password(h, p, u))
            .await
            .unwrap()
    );
    vault.delete_password(h, p, u).await.unwrap();
    assert!(!vault.has_password(h, p, u).await.unwrap());
}

#[tokio::test]
async fn loopback_mock_rd_gateway_handshake_and_bidirectional_tunnel_io() {
    async fn read_head(s: &mut TcpStream) -> String {
        let (mut head, mut b) = (Vec::new(), [0u8; 1]);
        while !head.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut b).await.unwrap();
            head.push(b[0]);
        }
        String::from_utf8_lossy(&head).into_owned()
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut out_c, _) = listener.accept().await.unwrap();
        assert!(
            read_head(&mut out_c)
                .await
                .starts_with("RDG_OUT_DATA /remoteDesktopGateway/")
        );
        out_c
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1073741824\r\n\r\n")
            .await
            .unwrap();
        let (mut in_c, _) = listener.accept().await.unwrap();
        assert!(
            read_head(&mut in_c)
                .await
                .starts_with("RDG_IN_DATA /remoteDesktopGateway/")
        );

        let mut left = Vec::new();
        let replies = [
            TsguPacket::HandshakeResponse {
                error_code: 0,
                ver_major: 1,
                ver_minor: 0,
                server_version: 1,
                extended_auth: 0,
            },
            TsguPacket::TunnelResponse {
                server_version: 1,
                status_code: 0,
                fields_present: HTTP_TUNNEL_RESPONSE_FIELD_TUNNEL_ID,
                tunnel_id: Some(777),
                caps_flags: None,
            },
            TsguPacket::TunnelAuthResponse {
                error_code: 0,
                fields_present: 0,
                redir_flags: None,
                idle_timeout: None,
            },
            TsguPacket::ChannelResponse {
                error_code: 0,
                fields_present: HTTP_CHANNEL_RESPONSE_FIELD_CHANNELID,
                channel_id: Some(55),
            },
        ];
        let mut reqs = Vec::new();
        for rep in &replies {
            reqs.push(read_tsgu_packet(&mut in_c, &mut left).await.unwrap());
            write_tsgu_packet(&mut out_c, rep).await.unwrap();
        }
        assert!(matches!(reqs[0], TsguPacket::HandshakeRequest { .. }));
        assert_eq!(
            reqs[1],
            TsguPacket::TunnelCreate {
                caps_flags: 0,
                fields_present: 0,
            }
        );
        if let TsguPacket::TunnelCreate { caps_flags, .. } = reqs[1] {
            let unsupported = HTTP_CAPABILITY_MESSAGING_CONSENT_SIGN
                | HTTP_CAPABILITY_MESSAGING_SERVICE_MSG
                | HTTP_CAPABILITY_REAUTH;
            assert_eq!(caps_flags & unsupported, 0);
        }
        assert!(matches!(reqs[2], TsguPacket::TunnelAuthorize { .. }));
        assert_eq!(
            reqs[3],
            TsguPacket::ChannelCreate {
                target_host: "target-rdp.corp.internal".to_string(),
                target_port: 3389,
                protocol: TSGU_PROTOCOL_RDP
            }
        );
        assert_eq!(
            read_tsgu_packet(&mut in_c, &mut left).await.unwrap(),
            TsguPacket::Data(b"TPKT-X224-HELLO".to_vec())
        );
        for p in [
            TsguPacket::KeepAlive,
            TsguPacket::Data(b"TPKT-X224-REPLY".to_vec()),
            TsguPacket::CloseChannel { status_code: 0 },
        ] {
            write_tsgu_packet(&mut out_c, &p).await.unwrap();
        }
    });

    let out_s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let local = out_s.local_addr().unwrap();
    let in_s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let params = RdgConnectParams {
        gateway_host: "127.0.0.1".to_string(),
        gateway_port: port,
        target_host: "target-rdp.corp.internal".to_string(),
        target_port: 3389,
        client_name: "pawsh-test".to_string(),
        username: "tester".to_string(),
        domain: Some("LAB".to_string()),
        password: SecretString::new("test-pass"),
        connect_timeout: Duration::from_secs(5),
    };
    let mut tunnel = connect_rdg_over_streams(out_s, in_s, local, &params)
        .await
        .unwrap();
    assert_eq!((tunnel.tunnel_id(), tunnel.channel_id()), (777, 55));
    tunnel.write_all(b"TPKT-X224-HELLO").await.unwrap();
    tunnel.flush().await.unwrap();
    let mut reply = [0u8; 32];
    let n = tunnel.read(&mut reply).await.unwrap();
    assert_eq!(&reply[..n], b"TPKT-X224-REPLY");
    assert_eq!(tunnel.read(&mut reply).await.unwrap(), 0);
    server.await.unwrap();
}
