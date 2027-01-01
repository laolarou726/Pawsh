//! "Connect via SSH host" picker, saved-row badge helper, service sync, and tests for `"pawsh.vnc"`.

use crate::PLUGIN_ID;
use crate::i18n::VncKey;
use crate::plugin::VncSharedState;
use crate::ui_plugin::VncUiMsg;
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
};
use parking_lot::RwLock;
use pawsh_plugin_api::{HostAction, ServiceRegistry, SshJumpTunnelProvider};
use pawsh_ui::components::{Banner, Button, ButtonVariant, Chip, ControlSize, Tone, labeled_field};
use pawsh_ui::{HostActionSink, MotionPolicy, WorkspaceRenderView, ui_rem};
use std::rc::Rc;
use std::sync::Arc;

/// Lazily synchronizes `SshJumpTunnelProvider` from `ServiceRegistry` into `VncSharedState`
/// using a fast read-check to avoid write-lock contention on steady-state render frames.
pub fn sync_vnc_ssh_service(shared: &Arc<RwLock<VncSharedState>>, services: &ServiceRegistry) {
    let live = services
        .get::<Arc<dyn SshJumpTunnelProvider>>()
        .map(|svc| Arc::clone(svc.as_ref()))
        .filter(|provider| provider.is_available());

    let needs_update = {
        let st = shared.read();
        match (&st.ssh_tunnel_provider, &live) {
            (None, None) => false,
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            _ => true,
        }
    };
    if needs_update {
        shared.write().ssh_tunnel_provider = live;
    }
}

/// Resolves a compact saved-host badge label (e.g. `"via Prod Bastion"` or `"via SSH"`).
pub fn saved_row_via_ssh_badge(ssh_host_id: &str, view: &WorkspaceRenderView<'_>) -> SharedString {
    if let Some(provider) = view
        .services
        .get::<Arc<dyn SshJumpTunnelProvider>>()
        .filter(|p| p.is_available())
        && let Some(host) = provider.find_host(ssh_host_id)
    {
        return view.fmt(VncKey::dialog_via_ssh_host(&host.name));
    }
    view.msg(VncKey::DialogViaSshBadge)
}

/// Renders the "Via SSH Host" selector inside the VNC Connection / Saved Hosts modal.
///
/// Gracefully degrades with a clear bilingual notice when `pawsh.ssh` is disabled or unavailable.
pub fn render_via_ssh_picker(
    selected_host_id: Option<&str>,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let provider = view
        .services
        .get::<Arc<dyn SshJumpTunnelProvider>>()
        .filter(|p| p.is_available());

    let Some(provider) = provider else {
        let mut helper = div()
            .id("vnc-via-ssh-unavailable")
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child(view.msg(VncKey::DialogViaSshUnavailable)),
            );

        if selected_host_id.is_some() {
            let clear_sink = Rc::clone(sink);
            helper = helper.child(
                Button::new("vnc-via-ssh-clear", view.msg(VncKey::DialogViaSshClear), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        clear_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                VncUiMsg::SetDraftViaSshHost(None),
                            ),
                            w,
                            cx,
                        );
                    }),
            );
        }
        return labeled_field(view.msg(VncKey::DialogFieldViaSsh), helper, ct).into_any_element();
    };

    let hosts = provider.list_hosts();
    let direct_sink = Rc::clone(sink);
    let mut chips = div().w_full().flex().flex_wrap().gap(ui_rem(5.0)).child(
        Chip::new(
            "vnc-via-ssh-direct",
            view.msg(VncKey::DialogViaSshDirect),
            ct,
        )
        .active(selected_host_id.is_none())
        .bordered(true)
        .size(ControlSize::Xs)
        .motion(motion)
        .on_click(move |w, cx| {
            direct_sink(
                HostAction::plugin_message(PLUGIN_ID, VncUiMsg::SetDraftViaSshHost(None)),
                w,
                cx,
            );
        }),
    );

    let mut matched_selected = selected_host_id.is_none();
    for (idx, host) in hosts.iter().enumerate() {
        let is_selected = selected_host_id == Some(host.id.as_str());
        if is_selected {
            matched_selected = true;
        }
        let label = if host.has_live_session {
            format!("● {} ({})", host.name, host.display_address())
        } else {
            format!("{} ({})", host.name, host.display_address())
        };
        let host_id = host.id.clone();
        let host_sink = Rc::clone(sink);
        chips = chips.child(
            Chip::new(("vnc-via-ssh-host", idx), label.clone(), ct)
                .active(is_selected)
                .bordered(true)
                .size(ControlSize::Xs)
                .max_width(300.0)
                .tooltip(label)
                .motion(motion)
                .on_click(move |w, cx| {
                    host_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            VncUiMsg::SetDraftViaSshHost(Some(host_id.clone())),
                        ),
                        w,
                        cx,
                    );
                }),
        );
    }

    let mut wrapper = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(chips);
    if hosts.is_empty() {
        wrapper = wrapper.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child(view.msg(VncKey::DialogViaSshNoHosts)),
        );
    } else if !matched_selected {
        let clear_sink = Rc::clone(sink);
        wrapper = wrapper.child(
            Banner::new(
                "vnc-via-ssh-missing",
                view.msg(VncKey::DialogViaSshMissingHost),
                ct,
            )
            .tone(Tone::Warning)
            .action(view.msg(VncKey::DialogViaSshClear), move |w, cx| {
                clear_sink(
                    HostAction::plugin_message(PLUGIN_ID, VncUiMsg::SetDraftViaSshHost(None)),
                    w,
                    cx,
                );
            })
            .motion(motion),
        );
    }

    labeled_field(view.msg(VncKey::DialogFieldViaSsh), wrapper, ct).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{VncPluginConfig, VncProfile, VncSecurityMode};
    use crate::plugin::VNC_EVENT_AUTH_PROMPT;
    use crate::rfb::session::VncDesktopSession;
    use pawsh_core::{
        ConnectionState, DesktopSession, DesktopSize, PluginId, SessionControlEvent, SessionId,
    };
    use pawsh_plugin_api::{
        EphemeralTunnelCloser, EphemeralTunnelHandle, EphemeralTunnelRequest, SshJumpHostSummary,
        SshJumpTunnelError,
    };
    use std::future::Future;
    use std::net::SocketAddr;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::sync::Notify;

    struct MockCloser {
        alive: AtomicBool,
        close_count: AtomicUsize,
    }

    impl MockCloser {
        fn new() -> Self {
            Self {
                alive: AtomicBool::new(true),
                close_count: AtomicUsize::new(0),
            }
        }
    }

    impl EphemeralTunnelCloser for MockCloser {
        fn close(&self) {
            self.alive.store(false, Ordering::Release);
            self.close_count.fetch_add(1, Ordering::AcqRel);
        }

        fn is_alive(&self) -> bool {
            self.alive.load(Ordering::Acquire)
        }
    }

    struct MockTunnelProvider {
        available: AtomicBool,
        bind_addr: SocketAddr,
        last_req: parking_lot::Mutex<Option<EphemeralTunnelRequest>>,
        closer: Arc<MockCloser>,
    }

    impl SshJumpTunnelProvider for MockTunnelProvider {
        fn is_available(&self) -> bool {
            self.available.load(Ordering::Acquire)
        }

        fn list_hosts(&self) -> Vec<SshJumpHostSummary> {
            if !self.is_available() {
                return Vec::new();
            }
            vec![SshJumpHostSummary {
                id: "bastion-vnc".to_string(),
                name: "VNC Bastion".to_string(),
                host: "bastion.lan".to_string(),
                port: 22,
                username: "ops".to_string(),
                jump_host: None,
                has_live_session: true,
            }]
        }

        fn open_tunnel<'a>(
            &'a self,
            req: EphemeralTunnelRequest,
            _cancel: Option<Arc<Notify>>,
        ) -> Pin<
            Box<dyn Future<Output = Result<EphemeralTunnelHandle, SshJumpTunnelError>> + Send + 'a>,
        > {
            Box::pin(async move {
                if !self.is_available() {
                    return Err(SshJumpTunnelError::ServiceUnavailable);
                }
                *self.last_req.lock() = Some(req.clone());
                let closer: Arc<dyn EphemeralTunnelCloser> =
                    Arc::clone(&self.closer) as Arc<dyn EphemeralTunnelCloser>;
                Ok(EphemeralTunnelHandle::new(
                    self.bind_addr,
                    "vnc-test-tun",
                    &req,
                    "VNC Bastion",
                    true,
                    closer,
                ))
            })
        }
    }

    #[test]
    fn vnc_profile_serde_backward_compat_via_ssh_host_id() {
        let legacy_toml = r#"
[[hosts]]
id = "vnc-legacy"
name = "Legacy VNC"
host = "desktop.lan"
port = 5900
"#;
        let val: toml::Value = toml::from_str(legacy_toml).expect("parse legacy vnc toml");
        let cfg = VncPluginConfig::from_toml_value(Some(&val));
        assert_eq!(cfg.hosts.len(), 1);
        assert_eq!(cfg.hosts[0].via_ssh_host_id, None);

        let mut prof = VncProfile::new("desktop.corp.internal", 5901);
        prof.via_ssh_host_id = Some("  bastion-vnc  ".to_string());
        let clean = prof.sanitized();
        assert_eq!(clean.via_ssh_host_id.as_deref(), Some("bastion-vnc"));

        let target = clean.to_session_target();
        let decoded = VncProfile::from_session_target(&target).expect("decode vnc target");
        assert_eq!(decoded.via_ssh_host_id.as_deref(), Some("bastion-vnc"));
        assert_eq!(decoded.host, "desktop.corp.internal");
        assert_eq!(decoded.endpoint_string(), "desktop.corp.internal:5901");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn vnc_via_ssh_dials_loopback_preserves_logical_endpoint_and_drops_tunnel() {
        // Spawn a minimal mock RFB 3.8 server offering VNC Auth (2) so the session emits an
        // auth prompt whose `endpoint` MUST equal the logical remote host `desktop.corp.internal:5901`
        // (NEVER `127.0.0.1:<ephemeral>`!).
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock rfb listener");
        let rfb_addr = listener.local_addr().expect("rfb addr");
        let rfb_task = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.write_all(b"RFB 003.008\n").await;
                let mut cli_ver = [0u8; 12];
                if stream.read_exact(&mut cli_ver).await.is_ok() {
                    // Offer 1 security type: VncAuth (2)
                    let _ = stream.write_all(&[1, 2]).await;
                    let mut chosen = [0u8; 1];
                    if stream.read_exact(&mut chosen).await.is_ok() {
                        // Send 16-byte challenge, wait for client disconnect.
                        let _ = stream.write_all(&[0x42u8; 16]).await;
                        let mut sink = [0u8; 16];
                        let _ = stream.read(&mut sink).await;
                    }
                }
            }
        });

        let closer = Arc::new(MockCloser::new());
        let provider = Arc::new(MockTunnelProvider {
            available: AtomicBool::new(true),
            bind_addr: rfb_addr,
            last_req: parking_lot::Mutex::new(None),
            closer: Arc::clone(&closer),
        });
        let services = ServiceRegistry::new();
        let svc: Arc<dyn SshJumpTunnelProvider> =
            Arc::clone(&provider) as Arc<dyn SshJumpTunnelProvider>;
        services.register(PluginId::from("pawsh.ssh"), Arc::new(svc));

        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        sync_vnc_ssh_service(&shared, &services);

        let mut profile = VncProfile::new("desktop.corp.internal", 5901);
        profile.via_ssh_host_id = Some("bastion-vnc".to_string());
        profile.security_mode = VncSecurityMode::VncAuthOnly;
        profile.allow_insecure_auth = true;
        profile.auto_reconnect = false;
        let target = profile.to_session_target();

        let mut session =
            VncDesktopSession::new(SessionId::new(), target, profile, Arc::clone(&shared));
        let mut streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize::new(1024, 768, 100),
            )
            .expect("start vnc session");

        // Expect auth prompt referencing the LOGICAL remote endpoint, not 127.0.0.1:<ephemeral>!
        let mut prompt_endpoint: Option<String> = None;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Some(SessionControlEvent::PluginEvent(ev))) =
                tokio::time::timeout(Duration::from_millis(200), streams.control_rx.recv()).await
                && ev.kind == VNC_EVENT_AUTH_PROMPT
                && let Some(req) = ev.downcast_ref::<crate::VncAuthPromptRequest>()
            {
                prompt_endpoint = Some(req.endpoint.clone());
                // Cancel auth prompt to trigger session exit & RAII tunnel teardown.
                shared
                    .read()
                    .broker
                    .resolve_auth_prompt(req.prompt_id, None);
                break;
            }
        }
        assert_eq!(
            prompt_endpoint.as_deref(),
            Some("desktop.corp.internal:5901"),
            "VNC auth/TOFU keying MUST preserve logical remote host, never 127.0.0.1:<ephemeral>"
        );

        // Wait for session exit and verify deterministic RAII tunnel teardown.
        let exit_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < exit_deadline {
            if let Ok(Some(SessionControlEvent::StateChanged(
                ConnectionState::Failed { .. } | ConnectionState::Disconnected { .. },
            ))) =
                tokio::time::timeout(Duration::from_millis(200), streams.control_rx.recv()).await
            {
                break;
            }
        }
        session.close();

        let req = provider
            .last_req
            .lock()
            .clone()
            .expect("provider open_tunnel was called");
        assert_eq!(req.ssh_host_id, "bastion-vnc");
        assert_eq!(req.remote_host, "desktop.corp.internal");
        assert_eq!(req.remote_port, 5901);
        assert!(
            !closer.is_alive() && closer.close_count.load(Ordering::Acquire) >= 1,
            "VNC EphemeralTunnelHandle MUST be torn down cleanly on cancel/disconnect"
        );

        rfb_task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn vnc_via_ssh_fails_cleanly_when_ssh_plugin_hot_disabled() {
        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let empty_services = ServiceRegistry::new();
        sync_vnc_ssh_service(&shared, &empty_services);
        assert!(shared.read().ssh_tunnel_provider().is_none());

        let mut profile = VncProfile::new("desktop.corp.internal", 5900);
        profile.via_ssh_host_id = Some("bastion-vnc".to_string());
        profile.auto_reconnect = false;
        let target = profile.to_session_target();

        let mut session =
            VncDesktopSession::new(SessionId::new(), target, profile, Arc::clone(&shared));
        let mut streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize::new(800, 600, 100),
            )
            .expect("start vnc session");

        let mut saw_failed = false;
        let mut saw_notice = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(200), streams.control_rx.recv()).await
            {
                Ok(Some(SessionControlEvent::Notice(_))) => saw_notice = true,
                Ok(Some(SessionControlEvent::StateChanged(ConnectionState::Failed { error }))) => {
                    assert!(error.contains("SSH"), "unexpected error: {error}");
                    saw_failed = true;
                    break;
                }
                Ok(Some(_)) => {}
                _ => break,
            }
        }
        session.close();
        assert!(
            saw_failed,
            "VNC must transition to Failed when SSH is disabled"
        );
        assert!(
            saw_notice,
            "VNC must emit bilingual notice when SSH is disabled"
        );
    }

    #[test]
    fn vnc_known_certs_preserve_distinct_logical_hostnames_and_draft_roundtrips() {
        use crate::rfb::tls::cert_sha256_fingerprint;
        use crate::ui_plugin::{VncUiMsg, VncUiPlugin};

        let shared = Arc::new(RwLock::new(VncSharedState::default()));
        let mut prof_a = VncProfile::new("vnc-a.corp.local", 5900);
        prof_a.via_ssh_host_id = Some("bastion-vnc".to_string());
        let mut prof_b = VncProfile::new("vnc-b.corp.local", 5900);
        prof_b.via_ssh_host_id = Some("bastion-vnc".to_string());

        let fp_a = cert_sha256_fingerprint(b"vnc-cert-a");
        let fp_b = cert_sha256_fingerprint(b"vnc-cert-b");
        {
            let mut st = shared.write();
            st.save_known_cert(prof_a.endpoint_string(), fp_a.clone());
            st.save_known_cert(prof_b.endpoint_string(), fp_b.clone());
        }
        assert_eq!(
            shared
                .read()
                .config
                .known_certs
                .get("vnc-a.corp.local:5900"),
            Some(&fp_a)
        );
        assert_eq!(
            shared
                .read()
                .config
                .known_certs
                .get("vnc-b.corp.local:5900"),
            Some(&fp_b)
        );
        assert!(
            !shared
                .read()
                .config
                .known_certs
                .contains_key("127.0.0.1:5900")
        );

        let mut ui = VncUiPlugin::new(Arc::clone(&shared));
        ui.handle_ui_msg(VncUiMsg::OpenConnectDialog);
        ui.handle_ui_msg(VncUiMsg::SetDraftViaSshHost(Some(
            "bastion-vnc".to_string(),
        )));
        ui.handle_ui_msg(VncUiMsg::EditHost(prof_a));
        assert_eq!(
            shared.read().config.hosts.len(),
            0,
            "EditHost loads draft without mutating saved list"
        );
        ui.handle_ui_msg(VncUiMsg::SaveDraft);
        assert_eq!(shared.read().config.hosts.len(), 1);
        assert_eq!(
            shared.read().config.hosts[0].via_ssh_host_id.as_deref(),
            Some("bastion-vnc")
        );
    }
}
