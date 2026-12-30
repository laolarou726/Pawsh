//! Unit tests for `SshUiPlugin` message dispatch, host events, vault, and lifecycle.

use super::*;
use crate::CLI_NO_SIDEBAR;
use crate::CLI_OPEN_SIDEBAR;
use crate::OVERLAY_HARDWARE_TOUCH;
use crate::OVERLAY_NEW_CONNECTION_MENU;
use crate::OVERLAY_TYPE_FILTER_MENU;
use crate::PEER_SFTP_PLUGIN_ID;
use crate::PEER_TUNNELS_PLUGIN_ID;
use crate::key_manager::CopyIdTarget;
use crate::key_manager::KeyManagerTab;
use crate::state::HostProxyChoice;
use pawsh_core::ConnectionState;
use pawsh_core::SessionId;
use pawsh_core::SplitDirection;
use pawsh_ssh::AuthResponse;
use pawsh_ssh::CredentialKey;
use pawsh_ssh::CredentialStore;
use pawsh_ssh::HostKeyDecision;
use pawsh_ssh::ProfileId;
use pawsh_ssh::ReconnectNoticeState;
use pawsh_ssh::SshAuthMethod;
use pawsh_ssh::SshPluginEvent;
use pawsh_ssh::SshTransportControl;
use pawsh_ssh::{AuthPrompt, AuthPromptKind, HostKeyPrompt, HostKeyStatus, SshProfile};
use pawsh_ui::I18nUiExt;
use std::time::Duration;

#[test]
fn transport_interaction_events_queue_modals_and_emit_transport_controls() {
    let (_, mut ui) = crate::create_plugin_pair();
    let sid_a = SessionId::new();
    let sid_b = SessionId::new();

    // 1. Incoming HostKeyChallenge opens OVERLAY_HOST_KEY
    let hk_prompt = HostKeyPrompt {
        request_id: 10,
        session_id: sid_a,
        host: "prod.example.com".into(),
        port: 22,
        key_type: "ssh-ed25519".into(),
        fingerprint_sha256: "SHA256:abc".into(),
        status: HostKeyStatus::Unknown,
    };
    let ev = HostEvent::SessionTransportEvent(
        SshPluginEvent::HostKeyChallenge(hk_prompt).into_plugin_event(sid_a),
    );
    let actions = ui.process_host_event(&ev);
    assert!(matches!(
        actions.first(),
        Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_HOST_KEY
    ));

    // 2. Concurrent second host-key prompt queues without overwriting the active one
    let hk_prompt_b = HostKeyPrompt {
        request_id: 11,
        session_id: sid_b,
        host: "staging.example.com".into(),
        port: 2222,
        key_type: "ssh-ed25519".into(),
        fingerprint_sha256: "SHA256:def".into(),
        status: HostKeyStatus::Mismatch {
            expected_fingerprint: "SHA256:old".into(),
        },
    };
    let ev_b = HostEvent::SessionTransportEvent(
        SshPluginEvent::HostKeyChallenge(hk_prompt_b).into_plugin_event(sid_b),
    );
    assert!(ui.process_host_event(&ev_b).is_empty());
    assert_eq!(
        ui.ui_state().active_host_key.as_ref().unwrap().request_id,
        10
    );

    // 3. Submitting decision emits SendTransportControl and advances queue to request 11
    let actions = ui.handle_ssh_message(SshUiMessage::SubmitHostKeyDecision {
        session_id: sid_a,
        request_id: 10,
        decision: HostKeyDecision::AcceptAndSave,
    });
    assert!(matches!(
        actions.first(),
        Some(HostAction::SendTransportControl { session_id, control })
            if *session_id == sid_a
                && SshTransportControl::from_transport_control(control)
                    == Some(SshTransportControl::HostKeyResponse {
                        request_id: 10,
                        decision: HostKeyDecision::AcceptAndSave,
                    })
    ));
    assert!(matches!(
        actions.get(1),
        Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_HOST_KEY
    ));
    assert_eq!(
        ui.ui_state().active_host_key.as_ref().unwrap().request_id,
        11
    );

    // 4. Closing session B purges its pending prompt and closes the overlay
    let actions = ui.process_host_event(&HostEvent::SessionClosed { session_id: sid_b });
    assert!(matches!(actions.first(), Some(HostAction::CloseOverlay)));
    assert!(ui.ui_state().active_host_key.is_none());

    // 5. AuthChallenge -> SubmitAuthResponse -> SendTransportControl(AuthResponse::Submit)
    let auth_ev = HostEvent::SessionTransportEvent(
        SshPluginEvent::AuthChallenge(AuthPrompt {
            request_id: 99,
            session_id: sid_a,
            host: "prod.example.com".into(),
            port: 22,
            username: "deploy".into(),
            kind: AuthPromptKind::Password,
            can_save: true,
            status_hint: None,
        })
        .into_plugin_event(sid_a),
    );
    let actions = ui.process_host_event(&auth_ev);
    assert!(matches!(
        actions.first(),
        Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_AUTH
    ));

    let actions = ui.handle_ssh_message(SshUiMessage::SubmitAuthResponse {
        session_id: sid_a,
        request_id: 99,
        secret: "hunter2".into(),
    });
    assert!(matches!(
        actions.first(),
        Some(HostAction::SendTransportControl { session_id, control })
            if *session_id == sid_a
                && SshTransportControl::from_transport_control(control)
                    == Some(SshTransportControl::AuthResponse {
                        request_id: 99,
                        response: AuthResponse::Submit("hunter2".into()),
                    })
    ));
    assert!(matches!(actions.get(1), Some(HostAction::CloseOverlay)));
}

#[test]
fn ui_messages_manage_saved_hosts_and_cli_sidebar_flags() {
    let (domain, mut ui) = crate::create_plugin_pair();
    let shared = Arc::clone(domain.shared_state());

    // CLI flag `--no-sidebar` hides sidebar immediately; `--open-sidebar` restores it
    ui.process_host_event(&HostEvent::CliFlag {
        flag: CLI_NO_SIDEBAR.to_string(),
        value: None,
    });
    assert!(!shared.read().sidebar_open);
    assert!(!ui.sidebar_presence.is_visible());

    ui.process_host_event(&HostEvent::CliFlag {
        flag: CLI_OPEN_SIDEBAR.to_string(),
        value: None,
    });
    assert!(shared.read().sidebar_open);
    assert!(ui.sidebar_presence.is_visible());

    // Saving a host draft upserts profile and emits SavePluginConfig
    let profile = SshProfile::new("web-01", "10.0.0.10", "ops");
    let pid = profile.id.clone();
    let actions = ui.handle_ssh_message(SshUiMessage::SaveHostDraft(Box::new(profile)));
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert_eq!(shared.read().saved_profiles.len(), 1);

    // Toggling favorite updates Arc<SshProfile> and persists
    let actions = ui.handle_ssh_message(SshUiMessage::ToggleProfileFavorite(pid.clone()));
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert!(shared.read().saved_profiles[0].favorite);

    // Deleting removes profile and persists
    let actions = ui.handle_ssh_message(SshUiMessage::DeleteProfile(pid));
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert_eq!(shared.read().saved_profiles, []);
}

#[test]
fn credential_vault_ui_messages_settings_tab_and_orphan_cleanup() {
    let store = Arc::new(pawsh_ssh::InMemoryCredentialStore::new());
    let (domain, mut ui) =
        crate::create_plugin_with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
    let shared = Arc::clone(domain.shared_state());

    // Settings tab registered cleanly as "ssh" using its i18n key label.
    let tabs = ui.settings_tabs();
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].id, TAB_SSH);
    assert_eq!(tabs[0].label, SshKey::SettingsTabLabel.key());
    let reg = pawsh_core::I18nRegistry::new();
    reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
    assert_eq!(
        reg.snapshot().resolve_settings_tab_label(&tabs[0]).as_ref(),
        "SSH"
    );
    // Subscribed events filter excludes high-frequency terminal output / bell / cwd hooks.
    let hooks = ui.subscribed_events();
    assert!(hooks.contains(HookFlags::ON_TRANSPORT_INTERACTION));
    assert!(hooks.contains(HookFlags::ON_SESSION_CLOSED));
    assert!(hooks.contains(HookFlags::ON_ACTIVE_PANE_CHANGED));
    assert!(!hooks.contains(HookFlags::ON_LINE_OUTPUT));
    assert!(!hooks.contains(HookFlags::ON_CWD_CHANGED));

    // Toggle credential settings.
    ui.handle_ssh_message(SshUiMessage::SetSaveCredentialsByDefault(false));
    ui.handle_ssh_message(SshUiMessage::SetRequireOsVerification(false));
    assert!(!shared.read().credentials_settings.save_by_default);
    assert!(!shared.read().credentials_settings.require_os_verification);
    ui.handle_ssh_message(SshUiMessage::SetSaveCredentialsByDefault(true));

    // Save host via SubmitHostEditor queues VaultTask::Store and never puts secret in config.toml.
    ui.ui_state.open_new_host();
    ui.ui_state.host_draft.name = "vault-a".into();
    ui.ui_state.host_draft.hostname = "10.20.30.40".into();
    ui.ui_state.host_draft.port = "22".into();
    ui.ui_state.host_draft.username = "ops".into();
    ui.ui_state.host_draft.auth = crate::HostAuthChoice::Password;
    ui.ui_state.host_draft.secret_input = "top-secret-pw".into();

    let actions = ui.handle_ssh_message(SshUiMessage::SubmitHostEditor);
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert_eq!(ui.ui_state.host_draft.secret_input, "");
    let cfg_toml = toml::to_string(&shared.read().to_config()).unwrap();
    assert!(!cfg_toml.contains("top-secret-pw"));
    assert!(
        ui.pending_vault_tasks
            .iter()
            .any(|t| matches!(t, VaultTask::Store { .. }))
    );
    ui.pending_vault_tasks.clear();

    // Add sibling profile sharing the exact same (host, port, username).
    let p1_id = shared.read().saved_profiles[0].id.clone();
    let mut p2 = SshProfile::new("vault-b", "10.20.30.40", "ops");
    p2.port = 22;
    p2.auth = SshAuthMethod::Password;
    let p2_id = p2.id.clone();
    shared.write().upsert_saved_profile(p2);

    // Deleting p1 must NOT queue VaultTask::Delete because p2 shares the password key.
    ui.handle_ssh_message(SshUiMessage::DeleteProfile(p1_id));
    assert!(
        !ui.pending_vault_tasks
            .iter()
            .any(|t| matches!(t, VaultTask::Delete(_)))
    );

    // Deleting p2 (the last profile) MUST queue VaultTask::Delete.
    ui.handle_ssh_message(SshUiMessage::DeleteProfile(p2_id));
    assert!(
        ui.pending_vault_tasks
            .iter()
            .any(|t| matches!(t, VaultTask::Delete(_)))
    );

    // Auth modal ToggleAuthRemember flips between SubmitAndSave and Submit.
    let sid = SessionId::new();
    ui.process_host_event(&HostEvent::SessionTransportEvent(
        SshPluginEvent::AuthChallenge(AuthPrompt {
            request_id: 7,
            session_id: sid,
            host: "10.20.30.40".into(),
            port: 22,
            username: "ops".into(),
            kind: AuthPromptKind::Password,
            can_save: true,
            status_hint: None,
        })
        .into_plugin_event(sid),
    ));
    assert!(ui.ui_state.auth_remember_credential);
    ui.ui_state.auth_input = "pw1".into();
    ui.handle_ssh_message(SshUiMessage::ToggleAuthRemember);
    assert!(!ui.ui_state.auth_remember_credential);
    let actions = ui.handle_ssh_message(SshUiMessage::SubmitActiveAuthPrompt {
        session_id: sid,
        request_id: 7,
    });
    assert!(matches!(
        actions.first(),
        Some(HostAction::SendTransportControl { control, .. })
            if SshTransportControl::from_transport_control(control)
                == Some(SshTransportControl::AuthResponse {
                    request_id: 7,
                    response: AuthResponse::Submit("pw1".into()),
                })
    ));
    assert_eq!(ui.ui_state.auth_input, "");

    // Re-enqueue with save_by_default = true and submit -> SubmitAndSave.
    ui.process_host_event(&HostEvent::SessionTransportEvent(
        SshPluginEvent::AuthChallenge(AuthPrompt {
            request_id: 8,
            session_id: sid,
            host: "10.20.30.40".into(),
            port: 22,
            username: "ops".into(),
            kind: AuthPromptKind::Password,
            can_save: true,
            status_hint: None,
        })
        .into_plugin_event(sid),
    ));
    ui.ui_state.auth_input = "pw2".into();
    let actions = ui.handle_ssh_message(SshUiMessage::SubmitActiveAuthPrompt {
        session_id: sid,
        request_id: 8,
    });
    assert!(matches!(
        actions.first(),
        Some(HostAction::SendTransportControl { control, .. })
            if SshTransportControl::from_transport_control(control)
                == Some(SshTransportControl::AuthResponse {
                    request_id: 8,
                    response: AuthResponse::SubmitAndSave("pw2".into()),
                })
    ));

    // 2FA KBI prompt with can_save=false hides remember and ignores ToggleAuthRemember.
    ui.process_host_event(&HostEvent::SessionTransportEvent(
        SshPluginEvent::AuthChallenge(AuthPrompt {
            request_id: 9,
            session_id: sid,
            host: "10.20.30.40".into(),
            port: 22,
            username: "ops".into(),
            kind: AuthPromptKind::KeyboardInteractive {
                instruction: "2FA".into(),
                prompt: "Code: ".into(),
                echo: false,
            },
            can_save: false,
            status_hint: None,
        })
        .into_plugin_event(sid),
    ));
    assert!(!ui.ui_state.auth_remember_credential);
    ui.handle_ssh_message(SshUiMessage::ToggleAuthRemember);
    assert!(!ui.ui_state.auth_remember_credential);
}

#[test]
fn hardware_key_touch_and_reconnect_notice_lifecycle() {
    let (_, mut ui) = crate::create_plugin_pair();
    let sid = SessionId::new();

    // 1. HardwareKeyTouchRequired opens OVERLAY_HARDWARE_TOUCH
    let touch_req = HostEvent::SessionTransportEvent(
        SshPluginEvent::HardwareKeyTouchRequired {
            session_id: sid,
            host: "prod.example.com".into(),
            key_type: "sk-ssh-ed25519@openssh.com".into(),
            application: "ssh:".into(),
            fingerprint: "SHA256:yubikey".into(),
        }
        .into_plugin_event(sid),
    );
    let actions = ui.process_host_event(&touch_req);
    assert!(matches!(
        actions.first(),
        Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_HARDWARE_TOUCH
    ));
    assert_eq!(
        ui.ui_state()
            .active_hardware_touch
            .as_ref()
            .map(|p| p.fingerprint.as_str()),
        Some("SHA256:yubikey")
    );

    // 2. HardwareKeyTouchCleared closes the overlay
    let touch_clear = HostEvent::SessionTransportEvent(
        SshPluginEvent::HardwareKeyTouchCleared { session_id: sid }.into_plugin_event(sid),
    );
    let actions = ui.process_host_event(&touch_clear);
    assert!(matches!(actions.first(), Some(HostAction::CloseOverlay)));
    assert!(ui.ui_state().active_hardware_touch.is_none());

    // 3. ReconnectNotice stores notice; Now & Cancel emit SshTransportControl
    let notice = pawsh_ssh::ReconnectNotice {
        session_id: sid,
        host: "prod.example.com".into(),
        state: ReconnectNoticeState::Reconnecting {
            attempt: 2,
            next_retry_ms: 1_000,
            reason: "network changed".into(),
        },
    };
    let notice_ev = HostEvent::SessionTransportEvent(
        SshPluginEvent::ReconnectNotice(notice.clone()).into_plugin_event(sid),
    );
    let actions = ui.process_host_event(&notice_ev);
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );
    assert_eq!(ui.ui_state().reconnect_notices.get(&sid), Some(&notice));

    // Structured SessionReconnectUpdate records max_attempts for status-bar attempt N/M label.
    let reconn_ev = HostEvent::SessionTransportEvent(
        pawsh_core::SessionReconnectUpdate::Reconnecting {
            attempt: 2,
            max_attempts: Some(10),
            next_retry_ms: 1_000,
            reason: Some("network changed".into()),
            can_cancel: true,
        }
        .into_plugin_event(SSH_TRANSPORT_ID, sid),
    );
    let _ = ui.process_host_event(&reconn_ev);
    assert_eq!(ui.ui_state().reconnect_max_attempts.get(&sid), Some(&10));

    let now_actions = ui.handle_ssh_message(SshUiMessage::TriggerReconnectNow(sid));
    assert!(matches!(
        now_actions.first(),
        Some(HostAction::SendTransportControl { session_id, control })
            if *session_id == sid
                && SshTransportControl::from_transport_control(control)
                    == Some(SshTransportControl::ReconnectNow)
    ));

    let cancel_actions = ui.handle_ssh_message(SshUiMessage::CancelSessionReconnect(sid));
    assert!(matches!(
        cancel_actions.first(),
        Some(HostAction::SendTransportControl { session_id, control })
            if *session_id == sid
                && SshTransportControl::from_transport_control(control)
                    == Some(SshTransportControl::CancelReconnect)
    ));

    // Starting a manual reconnect (Connecting) clears stale reconnect notices & max_attempts.
    let connecting_actions = ui.process_host_event(&HostEvent::SessionStateChanged {
        session_id: sid,
        state: ConnectionState::Connecting,
    });
    assert!(
        connecting_actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );
    assert!(!ui.ui_state().reconnect_notices.contains_key(&sid));
    assert!(!ui.ui_state().reconnect_max_attempts.contains_key(&sid));

    // Re-insert notice and verify SessionClosed clears notice cleanly
    let _ = ui.process_host_event(&notice_ev);
    assert!(ui.ui_state().reconnect_notices.contains_key(&sid));
    let close_actions = ui.process_host_event(&HostEvent::SessionClosed { session_id: sid });
    assert!(
        close_actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );
    assert!(!ui.ui_state().reconnect_notices.contains_key(&sid));
}

#[test]
fn reconnect_policy_proxy_vault_and_peer_plugin_tabs() {
    let store = Arc::new(pawsh_ssh::InMemoryCredentialStore::new());
    let (domain, mut ui) =
        crate::create_plugin_with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
    let shared = Arc::clone(domain.shared_state());

    // 1. Reconnect policy settings update shared state and persist config
    let actions = ui.handle_ssh_message(SshUiMessage::SetReconnectEnabled(false));
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert!(!shared.read().reconnect_policy.enabled);

    ui.handle_ssh_message(SshUiMessage::SetReconnectEnabled(true));
    ui.handle_ssh_message(SshUiMessage::SetReconnectOnWake(false));
    ui.handle_ssh_message(SshUiMessage::SetReconnectOnNetworkChange(false));
    ui.handle_ssh_message(SshUiMessage::SetReconnectMaxAttempts(20));
    {
        let st = shared.read();
        assert!(st.reconnect_policy.enabled);
        assert!(!st.reconnect_policy.reconnect_on_wake);
        assert!(!st.reconnect_policy.reconnect_on_network_change);
        assert_eq!(st.reconnect_policy.max_attempts, 20);
    }

    // 2. Host editor saves proxy password to VaultTask::Store (never TOML) + environment tag
    ui.ui_state.open_new_host();
    ui.ui_state.host_draft.name = "corp-prod".into();
    ui.ui_state.host_draft.hostname = "10.99.0.1".into();
    ui.ui_state.host_draft.username = "deploy".into();
    ui.handle_ssh_message(SshUiMessage::SetHostDraftProxy(HostProxyChoice::Socks5));
    assert_eq!(ui.ui_state.host_draft.proxy_port, "1080");
    ui.ui_state.host_draft.proxy_host = "proxy.corp.local".into();
    ui.ui_state.host_draft.proxy_username = "puser".into();
    ui.ui_state.host_draft.proxy_password = "super-proxy-secret".into();
    ui.handle_ssh_message(SshUiMessage::SetHostDraftEnvironment(
        crate::HostEnvironmentChoice::Production,
    ));

    let actions = ui.handle_ssh_message(SshUiMessage::SubmitHostEditor);
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert_eq!(ui.ui_state.host_draft.proxy_password, "");

    let expected_proxy_key = CredentialKey::proxy_password("proxy.corp.local", 1080, "puser");
    assert!(ui.pending_vault_tasks.iter().any(|t| matches!(
        t,
        VaultTask::Store { key, .. } if key == &expected_proxy_key
    )));

    let cfg_toml = toml::to_string(&shared.read().to_config()).unwrap();
    assert!(!cfg_toml.contains("super-proxy-secret"));
    let saved = Arc::clone(&shared.read().saved_profiles[0]);
    assert_eq!(saved.to_session_target().env_tag.as_deref(), Some("prod"));

    // Opening edit modal probes proxy credential key too
    ui.pending_vault_tasks.clear();
    ui.handle_ssh_message(SshUiMessage::OpenEditHostModal(saved));
    assert!(ui.pending_vault_tasks.iter().any(|t| matches!(
        t,
        VaultTask::ProbeExists(key) if key == &expected_proxy_key
    )));

    // 3. Quick SFTP and Tunnels buttons emit exact peer OpenPluginTab actions
    let sid = SessionId::new();
    let sftp_actions = ui.handle_ssh_message(SshUiMessage::OpenSftpForSession {
        session_id: Some(sid),
        title: "SFTP: corp-prod".into(),
    });
    assert!(matches!(
        sftp_actions.first(),
        Some(HostAction::OpenPluginTab {
            plugin_id,
            view_id,
            bound_session,
            ..
        }) if plugin_id.as_str() == PEER_SFTP_PLUGIN_ID
            && view_id == "sftp"
            && *bound_session == Some(sid)
    ));

    let tunnels_actions = ui.handle_ssh_message(SshUiMessage::OpenTunnelsView {
        session_id: Some(sid),
    });
    assert!(matches!(
        tunnels_actions.first(),
        Some(HostAction::OpenPluginTab {
            plugin_id,
            view_id,
            bound_session,
            ..
        }) if plugin_id.as_str() == PEER_TUNNELS_PLUGIN_ID
            && view_id == "tunnels"
            && *bound_session == Some(sid)
    ));
}

#[test]
fn sidebar_presence_controller_preserves_animating_flag_and_retargets_smoothly() {
    let (_, mut ui) = crate::create_plugin_pair();
    let balanced = MotionPolicy::balanced();
    ui.sidebar_presence.sync_policy(&balanced);
    ui.sidebar_presence.set_immediate(false);
    assert!(!ui.sidebar_presence.is_visible());
    assert!(!ui.sidebar_presence.is_animating());

    let t0 = std::time::Instant::now();
    ui.sidebar_presence.set_open_at(true, t0);
    assert!(ui.sidebar_presence.is_visible());
    assert!(ui.sidebar_presence.is_animating());

    // Advance partway through opening: progress moves smoothly, still animating (SIGWINCH deferred).
    ui.sidebar_presence
        .advance_to(t0 + Duration::from_millis(60));
    let mid = ui.sidebar_presence.clamped_value();
    assert!(mid > 0.05 && mid < 0.99, "unexpected mid progress {mid}");
    assert!(ui.sidebar_presence.is_animating());

    // Rapid reverse mid-flight stays visible and continues animating smoothly back to 0.
    ui.sidebar_presence
        .set_open_at(false, t0 + Duration::from_millis(60));
    assert!(ui.sidebar_presence.is_animating());
    assert!(ui.sidebar_presence.is_visible());

    // Advance to settle closed across realistic 16ms frame ticks.
    let mut cursor = t0 + Duration::from_millis(60);
    for _ in 0..80 {
        cursor += Duration::from_millis(16);
        ui.sidebar_presence.advance_to(cursor);
        if !ui.sidebar_presence.is_animating() {
            break;
        }
    }
    assert!(!ui.sidebar_presence.is_animating());
    assert!(!ui.sidebar_presence.is_visible());
}

#[test]
fn sidebar_filter_focus_clears_on_terminal_pane_focus_and_session_open() {
    let (_, mut ui) = crate::create_plugin_pair();
    ui.ui_state.focused_input = Some(SshInputFocus::SidebarFilter);

    let pane_actions =
        ui.process_host_event(&HostEvent::ActivePaneChanged(pawsh_core::PaneId::new()));
    assert_eq!(ui.ui_state.focused_input, None);
    assert!(
        pane_actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );

    ui.ui_state.focused_input = Some(SshInputFocus::SidebarFilter);
    let tab_actions = ui.process_host_event(&HostEvent::ActiveTabChanged(pawsh_core::TabId::new()));
    assert_eq!(ui.ui_state.focused_input, None);
    assert!(
        tab_actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );

    ui.ui_state.focused_input = Some(SshInputFocus::SidebarFilter);
    let open_actions = ui.process_host_event(&HostEvent::SessionOpened {
        session_id: SessionId::new(),
        target: pawsh_core::SessionTarget::local(&pawsh_core::LocalShellConfig::default()),
    });
    assert_eq!(ui.ui_state.focused_input, None);
    assert!(
        open_actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );

    // Modal inputs (e.g. AuthSecret) MUST NOT be blurred when SessionOpened fires.
    ui.ui_state.focused_input = Some(SshInputFocus::AuthSecret);
    let _ = ui.process_host_event(&HostEvent::SessionOpened {
        session_id: SessionId::new(),
        target: pawsh_core::SessionTarget::local(&pawsh_core::LocalShellConfig::default()),
    });
    assert_eq!(ui.ui_state.focused_input, Some(SshInputFocus::AuthSecret));
}

#[test]
fn openssh_parity_editor_toggles_and_key_manager_and_importer_ui_messages() {
    let dir = std::env::temp_dir().join(format!(
        "pawsh-ui-p14-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    let store = Arc::new(pawsh_ssh::InMemoryCredentialStore::new());
    let (domain, mut ui) =
        crate::create_plugin_with_credential_store(Arc::clone(&store) as Arc<dyn CredentialStore>);
    let shared = Arc::clone(domain.shared_state());
    {
        let mut st = shared.write();
        st.ssh_config_path_override = Some(dir.join("ssh_config"));
        st.ssh_config_sync.enabled = false;
        st.key_manager_runtime.write().ssh_dir_override = Some(dir.clone());
    }

    // 1. OpenSSH parity toggles & SubmitHostEditor persist all fields into SshSharedState.
    ui.ui_state.open_new_host();
    ui.ui_state.host_draft.name = "bastion-ssm".into();
    ui.ui_state.host_draft.hostname = "i-0deadbeef".into();
    ui.ui_state.host_draft.username = "ec2-user".into();
    ui.ui_state.host_draft.proxy_command = "aws ssm start-session --target %h".into();
    ui.ui_state.host_draft.certificate_files = "~/.ssh/id_ed25519-cert.pub".into();
    ui.ui_state.host_draft.set_env = "COLORTERM=truecolor".into();
    ui.ui_state.host_draft.send_env = "LANG LC_*".into();
    ui.handle_ssh_message(SshUiMessage::ToggleHostDraftForwardAgent);
    ui.handle_ssh_message(SshUiMessage::ToggleHostDraftForwardX11);
    ui.handle_ssh_message(SshUiMessage::ToggleHostDraftForwardX11Trusted);
    ui.handle_ssh_message(SshUiMessage::ToggleHostDraftGssapiAuth);
    ui.handle_ssh_message(SshUiMessage::ToggleHostDraftGssapiDelegate);

    let save_actions = ui.handle_ssh_message(SshUiMessage::SubmitHostEditor);
    assert!(
        save_actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    {
        let st = shared.read();
        assert_eq!(st.saved_profiles.len(), 1);
        let p = &st.saved_profiles[0];
        assert_eq!(
            p.proxy_command.as_deref(),
            Some("aws ssm start-session --target %h")
        );
        assert_eq!(
            p.certificate_files,
            vec![std::path::PathBuf::from("~/.ssh/id_ed25519-cert.pub")]
        );
        assert!(p.forward_agent);
        assert!(p.forward_x11);
        assert!(p.forward_x11_trusted);
        assert_eq!(p.set_env, vec![("COLORTERM".into(), "truecolor".into())]);
        assert_eq!(p.send_env, vec!["LANG".to_string(), "LC_*".to_string()]);
        assert!(p.gssapi_authentication);
        assert!(p.gssapi_delegate_credentials);
    }

    // 2. Key Manager UI flow: open -> scan -> copy public key -> generate -> copy-id queueing.
    let open_km = ui.handle_ssh_message(SshUiMessage::OpenKeyManager);
    assert!(matches!(
        open_km.first(),
        Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_KEY_MANAGER
    ));
    assert!(
        ui.pending_bg_tasks
            .iter()
            .any(|t| matches!(t, SshBgTask::ScanSshKeys))
    );
    ui.pending_bg_tasks.clear();

    // Generate a real Ed25519 key in temp dir & scan it into runtime.
    let key_path = dir.join("id_ed25519");
    let generated = pawsh_ssh::SshKeyManager::generate_and_save(
        pawsh_ssh::KeyAlgorithmSpec::Ed25519,
        &key_path,
        "test@pawsh",
        None,
        true,
    )
    .unwrap();
    shared.read().key_manager_runtime.write().scan_now();
    assert_eq!(shared.read().key_manager_runtime.read().keys.len(), 1);

    // Copy Public Key emits HostAction::WriteClipboard with exact OpenSSH key line.
    let copy_actions = ui.handle_ssh_message(SshUiMessage::CopyKeyPublicKey(
        generated.public_key_openssh.clone(),
    ));
    assert!(matches!(
        copy_actions.first(),
        Some(HostAction::WriteClipboard(text)) if text == &generated.public_key_openssh
    ));

    // SubmitGenerateKeyPair validates, zeroizes passphrase, and queues GenerateKeyPair task.
    ui.handle_ssh_message(SshUiMessage::SetKeyManagerTab(KeyManagerTab::Generate));
    ui.ui_state.key_manager.filename = "id_work_ed25519".into();
    ui.ui_state.key_manager.passphrase = "pass123".into();
    ui.ui_state.key_manager.confirm_passphrase = "pass123".into();
    ui.handle_ssh_message(SshUiMessage::SubmitGenerateKeyPair);
    assert_eq!(ui.ui_state.key_manager.passphrase, "");
    assert!(
        ui.pending_bg_tasks
            .iter()
            .any(|t| matches!(t, SshBgTask::GenerateKeyPair { .. }))
    );
    ui.pending_bg_tasks.clear();

    // StartCopyIdForKey + SelectCopyIdTarget + SubmitCopyId queues CopyId background task.
    ui.handle_ssh_message(SshUiMessage::StartCopyIdForKey(key_path));
    assert_eq!(ui.ui_state.key_manager.active_tab, KeyManagerTab::CopyId);
    let prof_id = shared.read().saved_profiles[0].id.clone();
    ui.handle_ssh_message(SshUiMessage::SelectCopyIdTarget(CopyIdTarget::Profile {
        profile_id: prof_id,
        label: "bastion-ssm".into(),
        address: "ec2-user@i-0deadbeef".into(),
        is_imported: false,
    }));
    ui.handle_ssh_message(SshUiMessage::SubmitCopyId);
    assert!(
        ui.pending_bg_tasks
            .iter()
            .any(|t| matches!(t, SshBgTask::CopyId { .. }))
    );
    ui.pending_bg_tasks.clear();

    // 3. Competitor Host Importer UI messages: open -> paste -> preview -> commit -> SavePluginConfig.
    let open_imp = ui.handle_ssh_message(SshUiMessage::OpenHostImporter);
    assert!(matches!(
        open_imp.first(),
        Some(HostAction::OpenOverlay(id)) if id.as_str() == OVERLAY_IMPORT_HOSTS
    ));
    ui.handle_ssh_message(SshUiMessage::SetImportInputMode(
        crate::ImportInputMode::Paste,
    ));
    ui.handle_ssh_message(SshUiMessage::SetImportPasteContent(
        "Label,Hostname,Port,Username,Groups\nweb-eu,10.80.0.10,2222,deploy,EU\n".into(),
    ));
    ui.handle_ssh_message(SshUiMessage::PreviewImport);
    assert_eq!(ui.ui_state.host_importer.preview_entries.len(), 1);
    assert_eq!(
        ui.ui_state.host_importer.detected_format,
        Some(pawsh_ssh::ImportSourceFormat::TermiusCsv)
    );
    let commit_actions = ui.handle_ssh_message(SshUiMessage::CommitHostImport);
    assert!(
        commit_actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert_eq!(shared.read().saved_profiles.len(), 2);
    assert!(
        shared
            .read()
            .saved_profiles
            .iter()
            .any(|p| p.name == "web-eu" && p.port == 2222)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

struct MockConnectionProvider {
    id: &'static str,
    meta: pawsh_plugin_api::ConnectionProviderMeta,
    actions: Vec<pawsh_plugin_api::ConnectionCreateAction>,
    entries: Vec<pawsh_plugin_api::QuickConnectEntry>,
    direct_prefix: &'static str,
}

impl pawsh_plugin_api::QuickConnectProvider for MockConnectionProvider {
    fn provider_id(&self) -> &'static str {
        self.id
    }

    fn parse_direct_target(&self, query: &str) -> Option<pawsh_plugin_api::QuickConnectEntry> {
        let trimmed = query.trim();
        if trimmed.to_ascii_lowercase().starts_with(self.direct_prefix) {
            let mut target = pawsh_core::SessionTarget::local_default();
            target.transport_id = self.id.to_string();
            target.label = trimmed.to_string();
            Some(pawsh_plugin_api::QuickConnectEntry {
                id: format!("{}:direct:{trimmed}", self.id),
                provider_id: self.id.to_string(),
                title: format!("Connect {trimmed}"),
                subtitle: trimmed.to_string(),
                badge: Some(self.meta.short_name.clone()),
                icon_path: self.meta.icon_path.clone(),
                color_tag: None,
                favorite: false,
                is_direct: true,
                target,
                edit_command: None,
                delete_command: None,
            })
        } else {
            None
        }
    }

    fn search_entries(&self, query: &str) -> Vec<pawsh_plugin_api::QuickConnectEntry> {
        let q = query.trim().to_ascii_lowercase();
        self.entries
            .iter()
            .filter(|e| {
                q.is_empty()
                    || e.title.to_ascii_lowercase().contains(&q)
                    || e.subtitle.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect()
    }

    fn provider_meta(&self) -> pawsh_plugin_api::ConnectionProviderMeta {
        self.meta.clone()
    }

    fn create_actions(&self) -> Vec<pawsh_plugin_api::ConnectionCreateAction> {
        self.actions.clone()
    }
}

fn make_mock_telnet_provider(with_entry: bool) -> Arc<dyn pawsh_plugin_api::QuickConnectProvider> {
    let mut target = pawsh_core::SessionTarget::local_default();
    target.transport_id = "telnet".to_string();
    target.label = "Core Switch".to_string();
    let entries = if with_entry {
        vec![pawsh_plugin_api::QuickConnectEntry {
            id: "telnet:host:sw1".to_string(),
            provider_id: "telnet".to_string(),
            title: "Core Switch".to_string(),
            subtitle: "10.0.0.1:23".to_string(),
            badge: Some("Telnet".to_string()),
            icon_path: Some("icons/terminal.svg".to_string()),
            color_tag: Some("#3B82F6".to_string()),
            favorite: true,
            is_direct: false,
            target,
            edit_command: None,
            delete_command: None,
        }]
    } else {
        Vec::new()
    };
    Arc::new(MockConnectionProvider {
        id: "telnet",
        meta: pawsh_plugin_api::ConnectionProviderMeta {
            provider_id: "telnet".to_string(),
            display_name: "Telnet / Raw TCP".to_string(),
            short_name: "Telnet/TCP".to_string(),
            icon_path: Some("icons/terminal.svg".to_string()),
            transport_schemes: vec!["telnet".to_string(), "tcp".to_string()],
            primary_create_command: Some(CommandId::new("pawsh.telnet.connect")),
            refresh_command: None,
            priority: 20,
            show_when_empty_in_filter: true,
        },
        actions: vec![
            pawsh_plugin_api::ConnectionCreateAction {
                id: "pawsh.telnet.connect".to_string(),
                label: "Telnet Connection".to_string(),
                description: Some("RFC 854 interactive session".to_string()),
                icon_path: Some("icons/terminal.svg".to_string()),
                command_id: CommandId::new("pawsh.telnet.connect"),
                shortcut_hint: None,
                priority: 20,
            },
            pawsh_plugin_api::ConnectionCreateAction {
                id: "pawsh.telnet.connect_raw_tcp".to_string(),
                label: "Raw TCP Socket".to_string(),
                description: Some("Direct TCP stream".to_string()),
                icon_path: Some("icons/terminal.svg".to_string()),
                command_id: CommandId::new("pawsh.telnet.connect_raw_tcp"),
                shortcut_hint: None,
                priority: 21,
            },
        ],
        entries,
        direct_prefix: "telnet://",
    })
}

fn make_mock_serial_provider() -> Arc<dyn pawsh_plugin_api::QuickConnectProvider> {
    let mut target = pawsh_core::SessionTarget::local_default();
    target.transport_id = "serial".to_string();
    target.label = "COM3".to_string();
    Arc::new(MockConnectionProvider {
        id: "serial",
        meta: pawsh_plugin_api::ConnectionProviderMeta {
            provider_id: "serial".to_string(),
            display_name: "Serial Ports".to_string(),
            short_name: "Serial".to_string(),
            icon_path: Some("icons/sliders.svg".to_string()),
            transport_schemes: vec!["serial".to_string()],
            primary_create_command: Some(CommandId::new("pawsh.serial.open_panel")),
            refresh_command: Some(CommandId::new("pawsh.serial.refresh_ports")),
            priority: 30,
            show_when_empty_in_filter: true,
        },
        actions: vec![pawsh_plugin_api::ConnectionCreateAction {
            id: "pawsh.serial.open_panel".to_string(),
            label: "Serial Port".to_string(),
            description: Some("COM / tty UART".to_string()),
            icon_path: Some("icons/sliders.svg".to_string()),
            command_id: CommandId::new("pawsh.serial.open_panel"),
            shortcut_hint: None,
            priority: 30,
        }],
        entries: vec![pawsh_plugin_api::QuickConnectEntry {
            id: "serial:port:COM3".to_string(),
            provider_id: "serial".to_string(),
            title: "COM3".to_string(),
            subtitle: "115200 8N1".to_string(),
            badge: Some("Serial Port".to_string()),
            icon_path: Some("icons/sliders.svg".to_string()),
            color_tag: None,
            favorite: false,
            is_direct: false,
            target,
            edit_command: None,
            delete_command: None,
        }],
        direct_prefix: "serial://",
    })
}

#[test]
fn new_connection_submenu_and_multi_protocol_sidebar_messages_work_cleanly() {
    let (_, mut ui) = crate::create_plugin_pair();

    // 1. Toggle submenu & type-filter popovers
    let toggle = ui.handle_ssh_message(SshUiMessage::ToggleNewConnectionMenu);
    assert!(matches!(
        toggle.as_slice(),
        [HostAction::TogglePopover(id)] if id.as_str() == OVERLAY_NEW_CONNECTION_MENU
    ));
    let toggle_filter = ui.handle_ssh_message(SshUiMessage::ToggleTypeFilterMenu);
    assert!(matches!(
        toggle_filter.as_slice(),
        [HostAction::TogglePopover(id)] if id.as_str() == OVERLAY_TYPE_FILTER_MENU
    ));

    // 2. Invoke connection action closes popover then invokes target plugin command
    let invoke = ui.handle_ssh_message(SshUiMessage::InvokeConnectionAction(CommandId::new(
        "pawsh.serial.open_panel",
    )));
    assert!(matches!(
        invoke.as_slice(),
        [HostAction::ClosePopover, HostAction::InvokeCommand(cmd)]
            if cmd.as_str() == "pawsh.serial.open_panel"
    ));

    // 3. Connect generic non-SSH SessionTarget in tab & vertical split
    let mut target = pawsh_core::SessionTarget::local_default();
    target.transport_id = "telnet".to_string();
    target.label = "Core Switch".to_string();
    let open_tab = ui.handle_ssh_message(SshUiMessage::ConnectSessionTarget(target.clone()));
    assert!(matches!(
        open_tab.as_slice(),
        [HostAction::OpenTab(t)] if t.transport_id == "telnet"
    ));
    let split = ui.handle_ssh_message(SshUiMessage::ConnectSessionTargetInSplit(target));
    assert!(matches!(
        split.as_slice(),
        [HostAction::SplitActive {
            direction: SplitDirection::Vertical,
            target: Some(t),
        }] if t.transport_id == "telnet"
    ));

    // 4. Connection type filter & section collapse toggles + reset_all cleanup
    let filter_set =
        ui.handle_ssh_message(SshUiMessage::SetSidebarTypeFilter(Some("telnet".into())));
    assert_eq!(ui.ui_state.sidebar_type_filter.as_deref(), Some("telnet"));
    assert!(matches!(
        filter_set.as_slice(),
        [HostAction::NotifyPluginUi]
    ));

    let collapse_on =
        ui.handle_ssh_message(SshUiMessage::ToggleSidebarSection("provider:telnet".into()));
    assert!(ui.ui_state.collapsed_sections.contains("provider:telnet"));
    assert!(matches!(
        collapse_on.as_slice(),
        [HostAction::NotifyPluginUi]
    ));

    let _ = ui.handle_ssh_message(SshUiMessage::ToggleSidebarSection("provider:telnet".into()));
    assert!(!ui.ui_state.collapsed_sections.contains("provider:telnet"));

    ui.ui_state
        .collapsed_sections
        .insert("provider:serial".into());
    ui.ui_state.reset_all();
    assert_eq!(ui.ui_state.sidebar_type_filter, None);
    assert_eq!(
        ui.ui_state.collapsed_sections,
        std::collections::HashSet::new()
    );
}

#[test]
fn submenu_actions_and_direct_targets_follow_enabled_providers_and_type_filter() {
    let (domain, _) = crate::create_plugin_pair();
    domain.shared_state().write().active = true;
    let ssh_provider: Arc<dyn pawsh_plugin_api::QuickConnectProvider> = Arc::new(
        crate::SshQuickConnectProvider::new(Arc::clone(domain.shared_state())),
    );
    let telnet_provider = make_mock_telnet_provider(true);
    let serial_provider = make_mock_serial_provider();

    // All three enabled: SSH + Telnet/Raw TCP + Serial appear in priority order
    let all_providers = vec![
        Arc::clone(&serial_provider),
        Arc::clone(&telnet_provider),
        Arc::clone(&ssh_provider),
    ];

    let actions = crate::sidebar::collect_connection_create_actions_from(&all_providers);
    let action_ids: Vec<&str> = actions.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(
        action_ids,
        vec![
            CMD_NEW_HOST,
            "pawsh.telnet.connect",
            "pawsh.telnet.connect_raw_tcp",
            "pawsh.serial.open_panel",
        ]
    );

    // Direct target resolution gives explicit protocols priority over SSH fallback
    let telnet_direct = crate::sidebar::collect_direct_connect_entries_from(
        "telnet://10.0.0.5",
        None,
        &all_providers,
        |t| format!("Connect to {t}"),
    );
    assert_eq!(telnet_direct.len(), 1);
    assert_eq!(telnet_direct[0].target.transport_id, "telnet");

    let serial_direct = crate::sidebar::collect_direct_connect_entries_from(
        "serial://COM4",
        None,
        &all_providers,
        |t| format!("Connect to {t}"),
    );
    assert_eq!(serial_direct.len(), 1);
    assert_eq!(serial_direct[0].target.transport_id, "serial");

    let ssh_direct = crate::sidebar::collect_direct_connect_entries_from(
        "ubuntu@10.0.1.42",
        None,
        &all_providers,
        |t| format!("Connect to {t}"),
    );
    assert_eq!(ssh_direct.len(), 1);
    assert_eq!(ssh_direct[0].target.transport_id, "ssh");

    // Active type filter restricts direct resolution strictly to that type
    assert_eq!(
        crate::sidebar::collect_direct_connect_entries_from(
            "telnet://10.0.0.5",
            Some("serial"),
            &all_providers,
            |t| format!("Connect to {t}"),
        ),
        Vec::new()
    );

    // Disabling Telnet removes Telnet & Raw TCP from submenu dynamically
    let ssh_and_serial = vec![Arc::clone(&ssh_provider), Arc::clone(&serial_provider)];
    let filtered_ids: Vec<String> =
        crate::sidebar::collect_connection_create_actions_from(&ssh_and_serial)
            .into_iter()
            .map(|a| a.id)
            .collect();
    assert_eq!(
        filtered_ids,
        vec![
            CMD_NEW_HOST.to_string(),
            "pawsh.serial.open_panel".to_string()
        ]
    );
}

#[test]
fn nested_folder_move_drag_drop_keyboard_modal_and_config_migration() {
    let (plugin, mut ui) = crate::create_plugin_pair();
    let shared = Arc::clone(plugin.shared_state());

    // Legacy flat `group` + slash/backslash paths normalize seamlessly on config load
    let mut legacy = SshProfile::new("web-1", "10.0.0.10", "ubuntu");
    legacy.group = Some("Prod".to_string());
    let mut messy = SshProfile::new("db-1", "10.0.0.20", "postgres");
    messy.group = Some("\\Prod\\\\EU/DB/".to_string());

    let cfg = SshPluginConfig {
        hosts: vec![legacy.clone(), messy],
        ..SshPluginConfig::default()
    };
    let toml_val = cfg.to_toml_value();
    let reloaded = SshPluginConfig::from_toml_value(Some(&toml_val));
    assert_eq!(reloaded.hosts[0].group.as_deref(), Some("Prod"));
    assert_eq!(reloaded.hosts[1].group.as_deref(), Some("Prod/EU/DB"));

    shared.write().apply_config(reloaded);

    // Collapse folder, then drag-and-drop move host into nested subfolder -> auto-expands ancestors
    ui.handle_ssh_message(SshUiMessage::ToggleFolderCollapsed("Prod".to_string()));
    ui.handle_ssh_message(SshUiMessage::ToggleFolderCollapsed("Prod/EU".to_string()));
    assert!(ui.ui_state().collapsed_folders.contains("Prod"));
    assert!(ui.ui_state().collapsed_folders.contains("Prod/EU"));

    let actions = ui.handle_ssh_message(SshUiMessage::MoveProfileToFolder {
        profile_id: legacy.id.clone(),
        folder: Some("Prod/EU/Web".to_string()),
    });
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert!(!ui.ui_state().collapsed_folders.contains("Prod"));
    assert!(!ui.ui_state().collapsed_folders.contains("Prod/EU"));
    assert_eq!(
        shared
            .read()
            .find_profile(&legacy.id)
            .unwrap()
            .group
            .as_deref(),
        Some("Prod/EU/Web")
    );

    // Keyboard-accessible "Move to folder…" modal flow: open -> ArrowDown -> Enter -> Root/folder
    let p_arc = shared.read().saved_profiles[0].clone();
    let open_actions = ui.handle_ssh_message(SshUiMessage::OpenMoveToFolderModal(p_arc));
    assert!(open_actions.iter().any(|a| matches!(
        a,
        HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_MOVE_TO_FOLDER
    )));
    assert_eq!(
        ui.ui_state().focused_input,
        Some(SshInputFocus::MoveFolderPath)
    );

    // Step selection down -> selects index 0 ("Root / No folder") and clears path_input
    let down = Keystroke::parse("down").unwrap();
    let step_outcome = ui
        .ui_state_mut_for_test()
        .handle_key_down(&down, Some(OVERLAY_MOVE_TO_FOLDER), true)
        .unwrap();
    let _ = ui.apply_input_outcome(step_outcome);
    assert_eq!(ui.ui_state().move_to_folder.selected_index, Some(0));
    assert_eq!(ui.ui_state().move_to_folder.path_input, "");

    // Confirm via Enter moves host back to root (group = None) and closes overlay
    let enter = Keystroke::parse("enter").unwrap();
    let enter_outcome = ui
        .ui_state_mut_for_test()
        .handle_key_down(&enter, Some(OVERLAY_MOVE_TO_FOLDER), true)
        .unwrap();
    let confirm_actions = ui.apply_input_outcome(enter_outcome);
    assert!(
        confirm_actions
            .iter()
            .any(|a| matches!(a, HostAction::CloseOverlay))
    );
    assert_eq!(shared.read().find_profile(&legacy.id).unwrap().group, None);
}

#[test]
fn latency_settings_toggle_and_session_lifecycle_cleanup() {
    let (plugin, mut ui) = crate::create_plugin_pair();
    let shared = Arc::clone(plugin.shared_state());
    let sid = SessionId::new();
    let pid = ProfileId::new();

    shared
        .write()
        .latency_tracker
        .record_success(sid, pid.clone(), Duration::from_millis(24));
    assert_eq!(
        shared
            .read()
            .latency_tracker
            .get(sid)
            .map(|s| s.last_rtt_ms),
        Some(24)
    );

    // Changing interval clamps and persists
    let actions = ui.handle_ssh_message(SshUiMessage::SetLatencyIntervalSecs(30));
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert_eq!(shared.read().latency_settings.interval_secs, 30);

    // Disabling latency clears active samples immediately
    let _ = ui.handle_ssh_message(SshUiMessage::SetLatencyEnabled(false));
    assert!(!shared.read().latency_settings.enabled);
    assert!(shared.read().latency_tracker.is_empty());

    // Re-enabling + disconnect/close removes stale sample cleanly
    let _ = ui.handle_ssh_message(SshUiMessage::SetLatencyEnabled(true));
    shared
        .write()
        .latency_tracker
        .record_success(sid, pid, Duration::from_millis(148));
    let _ = ui.process_host_event(&HostEvent::SessionStateChanged {
        session_id: sid,
        state: ConnectionState::Disconnected { reason: None },
    });
    assert!(shared.read().latency_tracker.get(sid).is_none());
}

#[test]
fn latency_show_in_tab_title_controls_only_tab_badge_and_preserves_status_and_legacy() {
    use gpui_kit::{px, size};
    use pawsh_core::{
        I18nRegistry, Locale, PluginId, SurfaceStyle, TabId, TerminalSize, ThemePalette, ThemeTone,
        WindowId,
    };
    use pawsh_plugin_api::{CommandRegistry, ServiceRegistry, StatusAlign};
    use pawsh_ui::motion::MotionPolicy;
    use pawsh_ui::{
        ResolvedTheme, SessionSummary, TabSummary, TerminalSettings, WorkspaceRenderView,
        host_action_sink,
    };

    let (plugin, mut ui) = crate::create_plugin_pair();
    let shared = Arc::clone(plugin.shared_state());
    shared.write().active = true;

    let reg = I18nRegistry::new();
    reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
    let i18n = reg.snapshot();
    let theme = Arc::new(ResolvedTheme::resolve(
        &ThemePalette::core_default(),
        &SurfaceStyle::core_opaque(),
    ));
    let motion = MotionPolicy::instant();
    let terminal_settings = TerminalSettings::default();
    let commands = CommandRegistry::new();
    let services = ServiceRegistry::new();
    let sink = host_action_sink(|_, _, _| {});

    let modern_profile = SshProfile::new("prod-web", "10.0.0.10", "ubuntu");
    let mut legacy_profile = SshProfile::new("cisco-core", "192.168.10.1", "admin");
    legacy_profile.legacy_compatibility = true;

    let modern_sid = SessionId::new();
    let legacy_sid = SessionId::new();
    let modern_target = modern_profile.to_session_target();
    let legacy_target = legacy_profile.to_session_target();

    let _ = ui.process_host_event(&HostEvent::SessionOpened {
        session_id: modern_sid,
        target: modern_target.clone(),
    });
    let _ = ui.process_host_event(&HostEvent::SessionOpened {
        session_id: legacy_sid,
        target: legacy_target,
    });

    // Seed live RTT samples for both sessions.
    {
        let mut st = shared.write();
        st.latency_tracker.record_success(
            modern_sid,
            modern_profile.id.clone(),
            Duration::from_millis(224),
        );
        st.latency_tracker
            .record_success(legacy_sid, legacy_profile.id, Duration::from_millis(42));
    }

    let modern_tab = TabSummary {
        id: TabId::new(),
        title: "prod-web".into(),
        transport_id: "ssh".into(),
        icon_path: None,
        color_tag: None,
        connection_state: ConnectionState::Connected,
        pane_count: 1,
        is_active: true,
        focused_session_id: Some(modern_sid),
        has_custom_title: false,
        is_plugin_view: false,
        running_command: None,
    };
    let legacy_tab = TabSummary {
        id: TabId::new(),
        title: "cisco-core".into(),
        transport_id: "ssh".into(),
        icon_path: None,
        color_tag: None,
        connection_state: ConnectionState::Connected,
        pane_count: 1,
        is_active: false,
        focused_session_id: Some(legacy_sid),
        has_custom_title: false,
        is_plugin_view: false,
        running_command: None,
    };
    let active_modern = SessionSummary {
        id: modern_sid,
        target: modern_target,
        title: "prod-web".into(),
        detail_text: None,
        connection_state: ConnectionState::Connected,
        size: TerminalSize::new(80, 24),
    };
    let tabs = [modern_tab.clone(), legacy_tab.clone()];

    let view = WorkspaceRenderView {
        window_id: WindowId::new(),
        theme: &theme,
        motion: &motion,
        i18n: &i18n,
        system_tone: ThemeTone::Dark,
        system_accent: None,
        terminal_settings: &terminal_settings,
        active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
        chrome_layout: pawsh_ui::ChromeLayoutState::default(),
        tabs: &tabs,
        active_tab: modern_tab.id,
        active_pane: None,
        active_session: Some(&active_modern),
        active_cursor: None,
        active_env_style: None,
        all_sessions: &[],
        zoomed_pane: None,
        font_zoom_percent: None,
        window_focused: true,
        viewport_size: size(px(1200.0), px(800.0)),
        active_overlay: None,
        active_popover: None,
        settings_open: false,
        active_settings_tab: None,
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: false,
        reduce_motion: false,
        commands: &commands,
        quick_connect: &[],
        plugin_descriptors: &[],
        services: &services,
    };

    // 1. Default (`enabled = true`, `show_in_tab_title = true`): tab badge & status bar render.
    assert!(shared.read().latency_settings.show_in_tab_title);
    assert!(
        ui.render_tab_badge(&modern_tab, &view).is_some(),
        "tab latency readout must render by default"
    );
    assert!(
        !ui.render_status_segments(StatusAlign::Left, &view, &sink)
            .is_empty(),
        "status bar latency readout must render by default"
    );

    // 2. Toggle `SetLatencyShowInTabTitle(false)`: persists config, notifies UI, keeps samples,
    //    hides tab latency, preserves status bar latency, sidebar snapshot, and LEGACY tab badge.
    let rev_before = shared.read().ui_revision.load(Ordering::Acquire);
    let actions = ui.handle_ssh_message(SshUiMessage::SetLatencyShowInTabTitle(false));
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. })),
        "toggling show_in_tab_title must persist plugin config"
    );
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi)),
        "toggling show_in_tab_title must repaint workbench UI immediately"
    );
    assert!(
        shared.read().ui_revision.load(Ordering::Acquire) > rev_before,
        "toggling show_in_tab_title must bump ui_revision"
    );
    assert!(!shared.read().latency_settings.show_in_tab_title);
    assert!(
        shared.read().latency_settings.enabled,
        "disabling tab latency must keep master latency monitoring enabled"
    );
    assert_eq!(
        shared
            .read()
            .latency_tracker
            .get(modern_sid)
            .map(|s| s.last_rtt_ms),
        Some(224),
        "disabling tab latency must preserve live RTT samples for sidebar and status bar"
    );
    assert!(
        ui.render_tab_badge(&modern_tab, &view).is_none(),
        "tab title latency readout must hide immediately when show_in_tab_title is false"
    );
    assert!(
        ui.render_tab_badge(&legacy_tab, &view).is_some(),
        "non-latency tab badges (LEGACY) must still render when tab latency is hidden"
    );
    assert!(
        !ui.render_status_segments(StatusAlign::Left, &view, &sink)
            .is_empty(),
        "status bar latency readout must remain visible when only tab title latency is hidden"
    );
    let sidebar_snap = shared.read().latency_tracker.snapshot();
    assert_eq!(
        sidebar_snap
            .for_profile(&modern_profile.id)
            .map(|s| s.last_rtt_ms),
        Some(224),
        "host sidebar latency snapshot must remain intact"
    );

    // 3. Master toggle off/on preserves `show_in_tab_title = false` independently.
    let _ = ui.handle_ssh_message(SshUiMessage::SetLatencyEnabled(false));
    assert!(!shared.read().latency_settings.enabled);
    assert!(!shared.read().latency_settings.show_in_tab_title);
    assert!(ui.render_tab_badge(&modern_tab, &view).is_none());
    assert!(
        ui.render_status_segments(StatusAlign::Left, &view, &sink)
            .is_empty()
    );
    let _ = ui.handle_ssh_message(SshUiMessage::SetLatencyEnabled(true));
    assert!(!shared.read().latency_settings.show_in_tab_title);
    shared.write().latency_tracker.record_success(
        modern_sid,
        modern_profile.id,
        Duration::from_millis(224),
    );
    assert!(
        ui.render_tab_badge(&modern_tab, &view).is_none(),
        "re-enabling master latency must keep tab title hidden while show_in_tab_title is false"
    );
    assert!(
        !ui.render_status_segments(StatusAlign::Left, &view, &sink)
            .is_empty(),
        "re-enabling master latency must restore status bar latency"
    );

    // 4. Re-enabling `SetLatencyShowInTabTitle(true)` immediately restores tab latency readout.
    let _ = ui.handle_ssh_message(SshUiMessage::SetLatencyShowInTabTitle(true));
    assert!(
        ui.render_tab_badge(&modern_tab, &view).is_some(),
        "tab title latency readout must reappear immediately when re-enabled"
    );

    // 5. Settings UI renders cleanly and global Settings search indexes the new control.
    assert!(ui.render_settings_tab(TAB_SSH, &view, &sink).is_some());
    let search_items = ui.settings_search_items(&view);
    let tab_latency_item = search_items
        .iter()
        .find(|item| item.title == SshKey::SettingsLatencyTabTitle.key())
        .expect("settings search must index SettingsLatencyTabTitle");
    assert_eq!(
        tab_latency_item.section.as_deref(),
        Some(SshKey::SettingsSecLatency.key())
    );
    assert_eq!(
        tab_latency_item.description.as_deref(),
        Some(SshKey::SettingsLatencyTabDesc.key())
    );
    assert!(tab_latency_item.keywords.iter().any(|k| k == "delay"));
    assert!(tab_latency_item.keywords.iter().any(|k| k == "tab title"));

    // Verify EN + zh-CN resolution of the indexed search entry.
    assert_eq!(
        reg.msg(SshKey::SettingsLatencyTabTitle),
        "Show Latency in Tab Title"
    );
    reg.set_locale(Locale::ZhCn);
    assert_eq!(
        reg.msg(SshKey::SettingsLatencyTabTitle),
        "在标签页标题中显示延迟"
    );
}

#[test]
fn deactivate_closes_move_to_folder_modal_even_when_input_unfocused() {
    let (plugin, mut ui) = crate::create_plugin_pair();
    let shared = Arc::clone(plugin.shared_state());
    let profile = SshProfile::new("prod-web", "10.0.0.10", "ubuntu");
    let cfg = SshPluginConfig {
        hosts: vec![profile],
        ..SshPluginConfig::default()
    };
    shared.write().apply_config(cfg);

    let p_arc = shared.read().saved_profiles[0].clone();
    let open_actions = ui.handle_ssh_message(SshUiMessage::OpenMoveToFolderModal(p_arc));
    assert!(open_actions.iter().any(|a| matches!(
        a,
        HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_MOVE_TO_FOLDER
    )));
    assert!(ui.ui_state().move_to_folder.profile_id.is_some());

    // Simulate clicking outside the text input so `focused_input` is cleared while the modal is open.
    let _ = ui.handle_ssh_message(SshUiMessage::FocusInput(None));
    assert_eq!(ui.ui_state().focused_input, None);

    let deactivate_actions = ui.perform_deactivate();
    assert!(
        deactivate_actions
            .iter()
            .any(|a| matches!(a, HostAction::CloseOverlay)),
        "hot-disable must emit CloseOverlay when Move-to-Folder modal is open even if unfocused"
    );
    assert!(ui.ui_state().move_to_folder.profile_id.is_none());
}

#[test]
fn path_picker_messages_update_host_draft_key_gen_and_importer_cleanly() {
    use crate::host_importer::ImportHostsField;
    use crate::key_manager::KeyManagerField;
    use crate::state::{HostAuthChoice, HostDraftField, SshInputFocus};

    let (_, mut ui) = crate::create_plugin_pair();

    // 1. Host editor path fields (IdentityFile, CustomAgentPath, multi-file CertificateFiles)
    ui.handle_ssh_message(SshUiMessage::SetHostDraftAuth(HostAuthChoice::PrivateKey));
    ui.handle_ssh_message(SshUiMessage::SetHostDraftValidationError(
        "old error".into(),
    ));
    let actions = ui.handle_ssh_message(SshUiMessage::SetHostDraftField {
        field: HostDraftField::IdentityFile,
        value: "/home/ops/.ssh/id_prod".into(),
    });
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );
    assert_eq!(
        ui.ui_state().host_draft.identity_file,
        "/home/ops/.ssh/id_prod"
    );
    assert!(ui.ui_state().host_draft.validation_error.is_none());
    assert_eq!(
        ui.ui_state().focused_input,
        Some(SshInputFocus::HostDraft(HostDraftField::IdentityFile))
    );

    let _ = ui.handle_ssh_message(SshUiMessage::SetHostDraftField {
        field: HostDraftField::CustomAgentPath,
        value: "/run/user/1000/ssh-agent.sock".into(),
    });
    assert_eq!(
        ui.ui_state().host_draft.custom_agent_path,
        "/run/user/1000/ssh-agent.sock"
    );

    let _ = ui.handle_ssh_message(SshUiMessage::SetHostDraftField {
        field: HostDraftField::CertificateFiles,
        value: "/keys/a-cert.pub, /keys/b-cert.pub".into(),
    });
    assert_eq!(
        ui.ui_state().host_draft.certificate_files,
        "/keys/a-cert.pub, /keys/b-cert.pub"
    );

    // 2. Key Manager save location sets filename_customized and clears overwrite confirmation
    ui.ui_state.key_manager.overwrite_confirmed = true;
    ui.ui_state.key_manager.validation_error = Some("stale".into());
    let _ = ui.handle_ssh_message(SshUiMessage::SetKeyGenFilename(
        "/tmp/custom_keys/id_deploy".into(),
    ));
    assert_eq!(
        ui.ui_state().key_manager.filename,
        "/tmp/custom_keys/id_deploy"
    );
    assert!(ui.ui_state().key_manager.filename_customized);
    assert!(!ui.ui_state().key_manager.overwrite_confirmed);
    assert!(ui.ui_state().key_manager.validation_error.is_none());
    assert_eq!(
        ui.ui_state().focused_input,
        Some(SshInputFocus::KeyManager(KeyManagerField::Filename))
    );

    // 3. Host Importer source path updates value and clears stale preview/error
    ui.ui_state.host_importer.has_previewed = true;
    ui.ui_state.host_importer.error = Some("previous failure".into());
    let _ = ui.handle_ssh_message(SshUiMessage::SetImportSourcePath(
        "/imports/termius.json".into(),
    ));
    assert_eq!(
        ui.ui_state().host_importer.source_path,
        "/imports/termius.json"
    );
    assert!(!ui.ui_state().host_importer.has_previewed);
    assert!(ui.ui_state().host_importer.error.is_none());
    assert_eq!(
        ui.ui_state().focused_input,
        Some(SshInputFocus::ImportHosts(ImportHostsField::SourcePath))
    );
}

#[test]
fn ssh_sub_menus_overview_and_search_anchors_work() {
    use gpui_kit::{px, size};
    use pawsh_core::{I18nRegistry, Locale, TabId, ThemeTone, WindowId};
    use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
    use pawsh_ui::{MotionPolicy, ResolvedTheme, TerminalSettings, host_action_sink};

    let shared = Arc::new(RwLock::new(SshSharedState::default()));
    let mut ui = SshUiPlugin::new(Arc::clone(&shared));
    let theme = ResolvedTheme::core_default();
    let reg = I18nRegistry::with_core_bundles(Locale::En);
    reg.register_bundles(&PluginId::from(PLUGIN_ID), crate::i18n::BUNDLES);
    let i18n = reg.snapshot();
    let terminal_settings = TerminalSettings::default();
    let commands = CommandRegistry::new();
    let services = ServiceRegistry::new();
    let motion = MotionPolicy::instant();
    let sink = host_action_sink(|_, _, _| {});
    let view = WorkspaceRenderView {
        window_id: WindowId::new(),
        theme: &theme,
        motion: &motion,
        i18n: &i18n,
        system_tone: ThemeTone::Dark,
        system_accent: None,
        terminal_settings: &terminal_settings,
        active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
        chrome_layout: pawsh_ui::ChromeLayoutState::default(),
        tabs: &[],
        active_tab: TabId::new(),
        active_pane: None,
        active_session: None,
        active_cursor: None,
        active_env_style: None,
        all_sessions: &[],
        zoomed_pane: None,
        font_zoom_percent: None,
        window_focused: true,
        viewport_size: size(px(1200.0), px(800.0)),
        active_overlay: None,
        active_popover: None,
        settings_open: true,
        active_settings_tab: Some(TAB_SSH),
        active_settings_sub_section: None,
        settings_highlight_anchor: None,
        mcp_server_enabled: false,
        reduce_motion: false,
        commands: &commands,
        quick_connect: &[],
        plugin_descriptors: &[],
        services: &services,
    };

    assert!(ui.settings_tab_description(TAB_SSH, &view).is_some());
    let subs = ui.settings_sub_sections(TAB_SSH, &view);
    let ids: Vec<&str> = subs.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, vec!["credentials", "config_sync", "connection"]);
    assert!(
        ui.render_settings_overview_header(TAB_SSH, &view, &sink)
            .is_some()
    );
    assert!(ui.render_settings_tab(TAB_SSH, &view, &sink).is_some());
    for id in &ids {
        assert!(
            ui.render_settings_sub_section(TAB_SSH, id, &view, &sink)
                .is_some()
        );
    }
    for item in ui.settings_search_items(&view) {
        assert!(
            item.anchor_id.as_deref().is_some_and(|a| ids.contains(&a)),
            "search item {} must target a valid SSH sub-section anchor",
            item.title
        );
    }
    ui.clear_settings_input_focus();
    assert!(!ui.wants_input(&view));
}
