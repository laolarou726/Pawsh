//! "Connect via SSH host" picker, saved-row badge helper, service sync, and tests for `"pawsh.rdp"`.

use crate::PLUGIN_ID;
use crate::i18n::RdpKey;
use crate::plugin::RdpSharedState;
use crate::ui_plugin::RdpUiMsg;
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
};
use parking_lot::RwLock;
use pawsh_plugin_api::{PluginActions, ServiceRegistry, SshJumpTunnelProvider};
use pawsh_ui::components::{Banner, Button, ButtonVariant, Chip, ControlSize, Tone, labeled_field};
use pawsh_ui::{HostActionSink, MotionPolicy, WorkspaceRenderView, ui_rem};
use std::rc::Rc;
use std::sync::Arc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Lazily synchronizes `SshJumpTunnelProvider` from `ServiceRegistry` into `RdpSharedState`
/// using a fast read-check to avoid write-lock contention on steady-state render frames.
pub fn sync_rdp_ssh_service(shared: &Arc<RwLock<RdpSharedState>>, services: &ServiceRegistry) {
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

/// Resolves a compact saved-profile badge label (e.g. `"via Prod Bastion"` or `"via SSH"`).
pub fn saved_row_via_ssh_badge(ssh_host_id: &str, view: &WorkspaceRenderView<'_>) -> SharedString {
    if let Some(provider) = view
        .services
        .get::<Arc<dyn SshJumpTunnelProvider>>()
        .filter(|p| p.is_available())
        && let Some(host) = provider.find_host(ssh_host_id)
    {
        return view.fmt(RdpKey::dialog_via_ssh_host(&host.name));
    }
    view.msg(RdpKey::DialogViaSshBadge)
}

/// Renders the "Via SSH Host" selector inside the RDP Connect / Edit Profile modal.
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
            .id("rdp-via-ssh-unavailable")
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
                    .child(view.msg(RdpKey::DialogViaSshUnavailable)),
            );

        if selected_host_id.is_some() {
            let clear_sink = Rc::clone(sink);
            helper = helper.child(
                Button::new("rdp-via-ssh-clear", view.msg(RdpKey::DialogViaSshClear), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        clear_sink(ACTIONS.message(RdpUiMsg::SetDraftViaSshHost(None)), w, cx);
                    }),
            );
        }
        return labeled_field(view.msg(RdpKey::DialogFieldViaSsh), helper, ct).into_any_element();
    };

    let hosts = provider.list_hosts();
    let direct_sink = Rc::clone(sink);
    let mut chips = div().w_full().flex().flex_wrap().gap(ui_rem(5.0)).child(
        Chip::new(
            "rdp-via-ssh-direct",
            view.msg(RdpKey::DialogViaSshDirect),
            ct,
        )
        .active(selected_host_id.is_none())
        .bordered(true)
        .size(ControlSize::Xs)
        .motion(motion)
        .on_click(move |w, cx| {
            direct_sink(ACTIONS.message(RdpUiMsg::SetDraftViaSshHost(None)), w, cx);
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
            Chip::new(("rdp-via-ssh-host", idx), label.clone(), ct)
                .active(is_selected)
                .bordered(true)
                .size(ControlSize::Xs)
                .max_width(300.0)
                .tooltip(label)
                .motion(motion)
                .on_click(move |w, cx| {
                    host_sink(
                        ACTIONS.message(RdpUiMsg::SetDraftViaSshHost(Some(host_id.clone()))),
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
                .child(view.msg(RdpKey::DialogViaSshNoHosts)),
        );
    } else if !matched_selected {
        let clear_sink = Rc::clone(sink);
        wrapper = wrapper.child(
            Banner::new(
                "rdp-via-ssh-missing",
                view.msg(RdpKey::DialogViaSshMissingHost),
                ct,
            )
            .tone(Tone::Warning)
            .action(view.msg(RdpKey::DialogViaSshClear), move |w, cx| {
                clear_sink(ACTIONS.message(RdpUiMsg::SetDraftViaSshHost(None)), w, cx);
            })
            .motion(motion),
        );
    }

    labeled_field(view.msg(RdpKey::DialogFieldViaSsh), wrapper, ct).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{RdpPluginConfig, RdpProfile, RdpSecurityProtocol, RdpTlsCertPolicy};
    use crate::rdp::session::RdpSession;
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
                id: "bastion-prod".to_string(),
                name: "Prod Bastion".to_string(),
                host: "bastion.corp.local".to_string(),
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
                    "rdp-test-tun",
                    &req,
                    "Prod Bastion",
                    true,
                    closer,
                ))
            })
        }
    }

    #[test]
    fn rdp_profile_serde_backward_compat_via_ssh_host_id() {
        // Legacy TOML config without `via_ssh_host_id` parses cleanly with `None`.
        let legacy_toml = r#"
[[profiles]]
id = "win-legacy"
name = "Legacy Win"
host = "10.0.0.10"
port = 3389
"#;
        let val: toml::Value = toml::from_str(legacy_toml).expect("parse legacy rdp toml");
        let cfg = RdpPluginConfig::from_toml_value(Some(&val));
        assert_eq!(cfg.profiles.len(), 1);
        assert_eq!(cfg.profiles[0].via_ssh_host_id, None);

        // With `via_ssh_host_id` set, roundtrips through TOML and SessionTarget cleanly.
        let mut prof = RdpProfile::new("win-srv.corp.local", 3389);
        prof.via_ssh_host_id = Some("  bastion-prod  ".to_string());
        prof.normalize();
        assert_eq!(prof.via_ssh_host_id.as_deref(), Some("bastion-prod"));

        let target = prof.to_session_target();
        let decoded = RdpProfile::from_session_target(&target).expect("decode target");
        assert_eq!(decoded.via_ssh_host_id.as_deref(), Some("bastion-prod"));
        assert_eq!(decoded.host, "win-srv.corp.local");
        assert_eq!(decoded.endpoint_string(), "win-srv.corp.local:3389");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rdp_via_ssh_dials_loopback_preserves_logical_host_and_drops_tunnel_on_failure() {
        // Spawn a local dummy TCP listener that accepts one connection and immediately closes it,
        // proving RDP actually dialed the ephemeral loopback port (NOT win-srv.corp.local!) and
        // deterministically tore down the EphemeralTunnelHandle on disconnect/failure.
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback sink");
        let sink_addr = listener.local_addr().expect("sink addr");
        let accepted = Arc::new(AtomicBool::new(false));
        let accepted_clone = Arc::clone(&accepted);
        let sink_task = tokio::spawn(async move {
            if let Ok((stream, _)) = listener.accept().await {
                accepted_clone.store(true, Ordering::Release);
                drop(stream);
            }
        });

        let closer = Arc::new(MockCloser::new());
        let provider = Arc::new(MockTunnelProvider {
            available: AtomicBool::new(true),
            bind_addr: sink_addr,
            last_req: parking_lot::Mutex::new(None),
            closer: Arc::clone(&closer),
        });
        let services = ServiceRegistry::new();
        let svc: Arc<dyn SshJumpTunnelProvider> =
            Arc::clone(&provider) as Arc<dyn SshJumpTunnelProvider>;
        services.register(PluginId::from("pawsh.ssh"), Arc::new(svc));

        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        sync_rdp_ssh_service(&shared, &services);

        let mut profile = RdpProfile::new("win-srv.corp.local", 3389);
        profile.via_ssh_host_id = Some("bastion-prod".to_string());
        // Use TLS mode so no initial NLA credential prompt blocks before dialing.
        profile.security_protocol = RdpSecurityProtocol::Tls;
        profile.tls_cert_policy = RdpTlsCertPolicy::Tofu;
        profile.reconnect_policy = crate::config::RdpReconnectPolicy::Off;
        profile.connect_timeout_secs = 5;

        let mut session = RdpSession::new(SessionId::new(), profile, Arc::clone(&shared));
        let mut streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize::new(800, 600, 100),
            )
            .expect("start rdp session");

        // Wait until the RDP session finishes connecting/failing after the mock peer closes.
        let mut saw_terminal = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(200), streams.control_rx.recv()).await
                && matches!(
                    ev,
                    SessionControlEvent::StateChanged(
                        ConnectionState::Failed { .. } | ConnectionState::Disconnected { .. }
                    )
                )
            {
                saw_terminal = true;
                break;
            }
        }
        session.close();

        assert!(saw_terminal, "RDP session should exit cleanly on EOF");
        assert!(
            accepted.load(Ordering::Acquire),
            "RDP session must have dialed the ephemeral 127.0.0.1:<port> tunnel endpoint"
        );
        let req = provider
            .last_req
            .lock()
            .clone()
            .expect("provider open_tunnel was called");
        assert_eq!(req.ssh_host_id, "bastion-prod");
        assert_eq!(req.remote_host, "win-srv.corp.local");
        assert_eq!(req.remote_port, 3389);
        assert!(
            !closer.is_alive() && closer.close_count.load(Ordering::Acquire) >= 1,
            "EphemeralTunnelHandle MUST be closed deterministically via RAII drop on disconnect/error"
        );

        sink_task.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rdp_via_ssh_fails_cleanly_when_ssh_plugin_hot_disabled() {
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        // Simulate pawsh.ssh disabled -> no SshJumpTunnelProvider in ServiceRegistry.
        let empty_services = ServiceRegistry::new();
        sync_rdp_ssh_service(&shared, &empty_services);
        assert!(shared.read().ssh_tunnel_provider().is_none());

        let mut profile = RdpProfile::new("win-srv.corp.local", 3389);
        profile.via_ssh_host_id = Some("bastion-prod".to_string());
        profile.security_protocol = RdpSecurityProtocol::Tls;
        profile.reconnect_policy = crate::config::RdpReconnectPolicy::Off;

        let mut session = RdpSession::new(SessionId::new(), profile, Arc::clone(&shared));
        let mut streams = session
            .start(
                &tokio::runtime::Handle::current(),
                DesktopSize::new(800, 600, 100),
            )
            .expect("start rdp session");

        let mut saw_failed = false;
        let mut saw_notice = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(200), streams.control_rx.recv()).await
            {
                Ok(Some(SessionControlEvent::Notice(_))) => saw_notice = true,
                Ok(Some(SessionControlEvent::StateChanged(ConnectionState::Failed { error }))) => {
                    assert!(
                        error.contains("SSH"),
                        "expected clear SSH unavailable error, got: {error}"
                    );
                    saw_failed = true;
                    break;
                }
                Ok(Some(_)) => {}
                _ => break,
            }
        }
        session.close();
        assert!(saw_failed, "must transition to Failed when SSH is disabled");
        assert!(
            saw_notice,
            "must surface bilingual notice when SSH is disabled"
        );
    }

    #[test]
    fn rdp_tofu_known_hosts_preserve_distinct_logical_hostnames_across_tunneled_servers() {
        use crate::rdp::tls::{TlsTrustDecision, evaluate_tofu_decision, sha256_fingerprint_hex};
        use crate::ui_plugin::{RdpUiMsg, RdpUiPlugin};

        let mut cfg = RdpPluginConfig::default();
        let mut srv_a = RdpProfile::new("win-a.corp.local", 3389);
        srv_a.via_ssh_host_id = Some("bastion-1".to_string());
        let mut srv_b = RdpProfile::new("win-b.corp.local", 3389);
        srv_b.via_ssh_host_id = Some("bastion-1".to_string());

        let cert_a = b"rdp-cert-server-a";
        let cert_b = b"rdp-cert-server-b";
        let fp_a = sha256_fingerprint_hex(cert_a);
        let fp_b = sha256_fingerprint_hex(cert_b);

        // Pin both under their logical endpoints (NOT 127.0.0.1:<ephemeral>).
        cfg.upsert_known_host(srv_a.endpoint_string(), fp_a);
        cfg.upsert_known_host(srv_b.endpoint_string(), fp_b);

        // Connecting to srv_a matches srv_a's cert and rejects srv_b's cert as mismatch.
        let (dec_a, _) = evaluate_tofu_decision(
            &srv_a.endpoint_string(),
            cert_a,
            "self-signed",
            cfg.lookup_known_host(&srv_a.endpoint_string()),
            |_| panic!("pinned logical endpoint must not prompt"),
        );
        assert_eq!(dec_a, TlsTrustDecision::TrustOnce);

        let mut saw_mismatch = false;
        let (dec_cross, _) = evaluate_tofu_decision(
            &srv_a.endpoint_string(),
            cert_b,
            "self-signed",
            cfg.lookup_known_host(&srv_a.endpoint_string()),
            |info| {
                assert_eq!(info.endpoint, "win-a.corp.local:3389");
                saw_mismatch = info.is_mismatch;
                TlsTrustDecision::Reject
            },
        );
        assert!(saw_mismatch);
        assert_eq!(dec_cross, TlsTrustDecision::Reject);

        // UI draft preserves via_ssh_host_id on select, save, and edit reload.
        let shared = Arc::new(RwLock::new(RdpSharedState::new()));
        let mut ui = RdpUiPlugin::new(Arc::clone(&shared));
        ui.draft.host.set_text("win-a.corp.local");
        ui.process_message(RdpUiMsg::SetDraftViaSshHost(Some("bastion-1".to_string())));
        ui.process_message(RdpUiMsg::SaveDraft { connect: false });
        assert_eq!(
            shared.read().config.profiles[0].via_ssh_host_id.as_deref(),
            Some("bastion-1")
        );
    }
}
