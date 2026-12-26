//! End-to-end loopback `VncDesktopSession` integration tests for the cleartext-auth guard.

use super::*;
use crate::plugin::{
    VNC_EVENT_INSECURE_AUTH_DISMISSED, VNC_EVENT_INSECURE_AUTH_PROMPT,
    VncInsecureAuthDismissedEvent, VncInsecureAuthPromptRequest,
};
use crate::rfb::auth::encrypt_vnc_challenge;
use pawsh_core::SecretString;
use tokio::net::TcpListener;

#[tokio::test]
async fn loopback_cleartext_auth_guard_prompts_and_handles_cancel_timeout_once_and_persist() {
    // 1. Cancel aborts cleanly without sending credentials, clears transient password, and does NOT auto-reconnect!
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            sock.write_all(b"RFB 003.008\n").await.unwrap();
            let mut ver = [0u8; 12];
            sock.read_exact(&mut ver).await.unwrap();
            sock.write_all(&[1u8, crate::rfb::security_type::VNC_AUTH])
                .await
                .unwrap();
            let mut extra = [0u8; 16];
            let n = sock.read(&mut extra).await.unwrap();
            assert_eq!(n, 0, "no credentials or selection may be sent after cancel");
        });

        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let mut profile = VncProfile::new("127.0.0.1", port);
        profile.auto_reconnect = true; // Must STILL not reconnect after user declines!
        let ep = profile.endpoint_string();
        shared
            .read()
            .broker
            .stash_transient_password(ep.clone(), SecretString::new("never-sent"));

        let mut session = VncDesktopSession::new(
            SessionId::new(),
            profile.to_session_target(),
            profile,
            Arc::clone(&shared),
        );
        let mut streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize {
                    width: 64,
                    height: 64,
                    scale_factor_percent: 100,
                },
            )
            .unwrap();

        let failed = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = streams.control_rx.recv().await {
                match ev {
                    SessionControlEvent::PluginEvent(pe)
                        if pe.kind == VNC_EVENT_INSECURE_AUTH_PROMPT =>
                    {
                        let req = pe.downcast_ref::<VncInsecureAuthPromptRequest>().unwrap();
                        assert_eq!(req.scheme_label, "VNC Auth");
                        assert!(shared.read().broker.resolve_insecure_auth_prompt(
                            req.prompt_id,
                            InsecureAuthDecision::Cancel,
                        ));
                    }
                    SessionControlEvent::StateChanged(ConnectionState::Failed { error }) => {
                        return error;
                    }
                    _ => {}
                }
            }
            String::new()
        })
        .await
        .unwrap();
        assert!(failed.contains("VNC Auth"));
        // Transient password must have been cleared on abort.
        assert!(shared.read().broker.take_transient_password(&ep).is_none());
        server.await.unwrap();
        session.close();
    }

    // 2. Timeout aborts cleanly without hanging and emits dismiss event so UI closes stale modal!
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            sock.write_all(b"RFB 003.008\n").await.unwrap();
            let mut ver = [0u8; 12];
            sock.read_exact(&mut ver).await.unwrap();
            sock.write_all(&[1u8, crate::rfb::security_type::VNC_AUTH])
                .await
                .unwrap();
            let mut extra = [0u8; 16];
            let n = sock.read(&mut extra).await.unwrap();
            assert_eq!(n, 0, "no credentials may be sent after prompt timeout");
        });

        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let profile = VncProfile::new("127.0.0.1", port);
        let mut session = VncDesktopSession::new(
            SessionId::new(),
            profile.to_session_target(),
            profile,
            Arc::clone(&shared),
        )
        .with_insecure_auth_prompt_timeout(Duration::from_millis(80));
        let mut streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize {
                    width: 64,
                    height: 64,
                    scale_factor_percent: 100,
                },
            )
            .unwrap();

        let mut saw_prompt_id = None;
        let mut saw_dismissed = false;
        let mut saw_failed = false;
        tokio::time::timeout(Duration::from_secs(5), async {
            while !(saw_dismissed && saw_failed) {
                if let Some(ev) = streams.control_rx.recv().await {
                    match ev {
                        SessionControlEvent::PluginEvent(pe)
                            if pe.kind == VNC_EVENT_INSECURE_AUTH_PROMPT =>
                        {
                            let req = pe.downcast_ref::<VncInsecureAuthPromptRequest>().unwrap();
                            saw_prompt_id = Some(req.prompt_id);
                        }
                        SessionControlEvent::PluginEvent(pe)
                            if pe.kind == VNC_EVENT_INSECURE_AUTH_DISMISSED =>
                        {
                            let ev = pe.downcast_ref::<VncInsecureAuthDismissedEvent>().unwrap();
                            assert_eq!(Some(ev.prompt_id), saw_prompt_id);
                            saw_dismissed = true;
                        }
                        SessionControlEvent::StateChanged(ConnectionState::Failed { .. }) => {
                            saw_failed = true;
                        }
                        _ => {}
                    }
                }
            }
        })
        .await
        .unwrap();
        assert!(saw_prompt_id.is_some());
        assert!(saw_dismissed && saw_failed);
        server.await.unwrap();
        session.close();
    }

    // 3. ConnectOnce connects without mutating saved profile; ConnectAndAllowProfile persists `allow_insecure_auth = true`.
    for (decision, expect_persisted) in [
        (InsecureAuthDecision::ConnectOnce, false),
        (InsecureAuthDecision::ConnectAndAllowProfile, true),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server_pw = SecretString::new("okpass");
        let server_pw_clone = server_pw.clone();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            sock.write_all(b"RFB 003.008\n").await.unwrap();
            let mut ver = [0u8; 12];
            sock.read_exact(&mut ver).await.unwrap();
            sock.write_all(&[1u8, crate::rfb::security_type::VNC_AUTH])
                .await
                .unwrap();
            let mut chosen = [0u8; 1];
            sock.read_exact(&mut chosen).await.unwrap();
            assert_eq!(chosen[0], crate::rfb::security_type::VNC_AUTH);
            let challenge = [7u8; 16];
            sock.write_all(&challenge).await.unwrap();
            let mut resp = [0u8; 16];
            sock.read_exact(&mut resp).await.unwrap();
            assert_eq!(resp, *encrypt_vnc_challenge(&challenge, &server_pw_clone));
            sock.write_all(&0u32.to_be_bytes()).await.unwrap();
            let mut sh = [0u8; 1];
            sock.read_exact(&mut sh).await.unwrap();
            let mut init = Vec::new();
            init.extend_from_slice(&32u16.to_be_bytes());
            init.extend_from_slice(&32u16.to_be_bytes());
            init.extend_from_slice(&RfbPixelFormat::bgra32_le().to_wire_bytes());
            init.extend_from_slice(&4u32.to_be_bytes());
            init.extend_from_slice(b"Okay");
            sock.write_all(&init).await.unwrap();
        });

        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let mut profile = VncProfile::new("127.0.0.1", port);
        profile.auto_reconnect = false;
        let profile_id = profile.id.clone();
        shared.write().upsert_host(profile.clone());
        shared
            .read()
            .broker
            .stash_transient_password(profile.endpoint_string(), server_pw);

        let mut session = VncDesktopSession::new(
            SessionId::new(),
            profile.to_session_target(),
            profile,
            Arc::clone(&shared),
        );
        let mut streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize {
                    width: 32,
                    height: 32,
                    scale_factor_percent: 100,
                },
            )
            .unwrap();

        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(ev) = streams.control_rx.recv().await {
                match ev {
                    SessionControlEvent::PluginEvent(pe)
                        if pe.kind == VNC_EVENT_INSECURE_AUTH_PROMPT =>
                    {
                        let req = pe.downcast_ref::<VncInsecureAuthPromptRequest>().unwrap();
                        assert!(
                            shared
                                .read()
                                .broker
                                .resolve_insecure_auth_prompt(req.prompt_id, decision)
                        );
                    }
                    SessionControlEvent::TitleChanged(ref t) if t == "Okay" => break,
                    _ => {}
                }
            }
        })
        .await
        .unwrap();

        let persisted = shared
            .read()
            .config
            .hosts
            .iter()
            .find(|h| h.id == profile_id)
            .unwrap()
            .allow_insecure_auth;
        assert_eq!(persisted, expect_persisted);

        server.await.unwrap();
        session.close();
    }
}
