//! Unit and headless GPUI integration tests for `pawsh.notifications`.

use crate::*;
use gpui_kit::{Context, Render, SharedString, TestAppContext, Window, div, px, size};
use pawsh_core::{Locale, PaneId, PluginId, SessionId, TabId, global_i18n};
use pawsh_plugin_api::{
    CommandId, HookFlags, HostEvent, NotificationUrgency, ObserverInterest, PluginHost,
    TerminalNotificationPayload, TerminalNotificationSource,
};
use pawsh_ssh::credentials::{CredentialStore, InMemoryCredentialStore};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn register_test_translations() {
    let i18n = global_i18n();
    i18n.set_locale(Locale::En);
    i18n.register_bundles(&PluginId::from(PLUGIN_ID), i18n::BUNDLES);
}

#[test]
fn i18n_en_and_zh_cn_bundles_have_exact_key_parity() {
    let en_entries = i18n::BUNDLE_EN.collect_entries();
    let zh_entries = i18n::BUNDLE_ZH_CN.collect_entries();
    let en_keys: HashSet<&str> = en_entries.iter().map(|(k, _)| k.as_str()).collect();
    let zh_keys: HashSet<&str> = zh_entries.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(en_keys.len(), en_entries.len());
    assert_eq!(zh_keys.len(), zh_entries.len());
    assert_eq!(en_keys, zh_keys, "EN and ZH-CN keys must match 1:1");
    for (_, v) in en_entries.iter().chain(zh_entries.iter()) {
        assert_ne!(v.trim(), "");
    }

    let cmd_en_entries = i18n::CMD_BUNDLE_EN.collect_entries();
    let cmd_zh_entries = i18n::CMD_BUNDLE_ZH_CN.collect_entries();
    let cmd_en: HashSet<&str> = cmd_en_entries.iter().map(|(k, _)| k.as_str()).collect();
    let cmd_zh: HashSet<&str> = cmd_zh_entries.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(cmd_en, cmd_zh, "CMD EN and ZH-CN keys must match 1:1");
}

#[test]
fn config_roundtrips_and_defaults_are_sane_with_zero_secrets() {
    let def = NotificationsConfig::default();
    assert!(def.enabled);
    assert_eq!(def.focus_scope, NotifyFocusScope::UnfocusedWindowOrTab);
    assert_eq!(def.min_duration_secs, 3);
    assert_eq!(def.status_filter, NotifyStatusFilter::All);
    assert!(def.include_command_text);
    assert!(def.include_exit_code);
    assert!(!def.notify_on_bell);
    assert!(def.notify_on_terminal_osc);
    assert_eq!(def.min_osc_urgency, NotificationUrgency::Low);
    assert!(def.critical_always_notify);
    assert_eq!(def.osc_cooldown_ms, DEFAULT_OSC_COOLDOWN_MS);
    assert_eq!(
        def.alerts.silence_threshold_secs,
        DEFAULT_SILENCE_THRESHOLD_SECS
    );
    assert!(!def.alerts.activity_watch_all_tabs);
    assert_eq!(
        def.alerts.activity_cooldown_secs,
        DEFAULT_ACTIVITY_COOLDOWN_SECS
    );
    assert!(def.push.routing.on_command_finished);
    assert!(def.push.routing.on_trigger_match);
    assert!(def.push.routing.on_silence_alert);
    assert!(def.push.routing.on_activity_alert);

    let mut custom = NotificationsConfig {
        enabled: true,
        focus_scope: NotifyFocusScope::Always,
        min_duration_secs: 10,
        status_filter: NotifyStatusFilter::FailedOnly,
        include_command_text: false,
        include_exit_code: true,
        notify_on_bell: true,
        ignored_commands: vec!["nvim".to_string(), "htop".to_string()],
        notify_on_terminal_osc: false,
        min_osc_urgency: NotificationUrgency::Critical,
        critical_always_notify: false,
        osc_cooldown_ms: 5_000,
        alerts: AlertsConfig {
            silence_threshold_secs: 120,
            activity_watch_all_tabs: true,
            activity_cooldown_secs: 30,
            show_in_app_toast: false,
        },
        push: RemotePushConfig::default(),
    };
    custom.push.ntfy.enabled = true;
    custom.push.ntfy.topic = "ops-alerts".to_string();
    custom.push.slack.enabled = true;
    custom.push.telegram.enabled = true;
    custom.push.telegram.chat_id = "12345".to_string();

    let raw = custom.to_toml();
    assert_eq!(NotificationsConfig::from_toml(Some(&raw)), custom);
    assert_eq!(NotificationsConfig::from_toml(None), def);

    let serialized = toml::to_string(&custom).unwrap();
    assert!(!serialized.contains("token"));
    assert!(!serialized.contains("secret"));
    assert!(!serialized.contains("hooks.slack.com"));

    let legacy: toml::Value = toml::from_str(
        r"
enabled = true
min_duration_secs = 5
osc_cooldown_ms = 999999
",
    )
    .unwrap();
    let parsed = NotificationsConfig::from_toml(Some(&legacy));
    assert!(parsed.notify_on_terminal_osc);
    assert_eq!(parsed.min_osc_urgency, NotificationUrgency::Low);
    assert_eq!(parsed.osc_cooldown_ms, MAX_OSC_COOLDOWN_MS);
    assert_eq!(
        parsed.alerts.silence_threshold_secs,
        DEFAULT_SILENCE_THRESHOLD_SECS
    );
}

#[test]
fn trigger_rules_enforce_duration_focus_status_ignored_and_formatting() {
    register_test_translations();
    let tab_id = TabId::new();
    let pane_id = PaneId::new();
    let cfg = NotificationsConfig::default();

    let make_ev = |cmd: &'static str, exit_code, duration_ms, win_f, pane_f| CommandFinishedInput {
        window_id: 42,
        tab_id,
        pane_id,
        block_id: 7,
        command: cmd,
        exit_code,
        duration_ms,
        session_title: "PowerShell",
        window_focused: win_f,
        pane_focused: pane_f,
    };

    assert!(
        evaluate_command_finished(&cfg, &make_ev("cargo test", Some(0), 2_999, false, false))
            .is_none()
    );
    let ok = evaluate_command_finished(
        &cfg,
        &make_ev("cargo test --workspace", Some(0), 12_400, false, true),
    )
    .expect("unfocused window >= 3s should notify");
    assert_eq!(
        ok.tag,
        format!("pawsh.cmd:42:{}:{}:7", tab_id.as_u64(), pane_id.as_u64())
    );
    assert!(ok.title.contains("Command succeeded"));
    assert!(ok.body.contains("cargo test --workspace"));

    assert!(
        evaluate_command_finished(&cfg, &make_ev("cargo test", Some(0), 5_000, true, true))
            .is_none()
    );
    assert!(
        evaluate_command_finished(&cfg, &make_ev("cargo test", Some(0), 5_000, true, false))
            .is_some()
    );

    let failed_only = NotificationsConfig {
        status_filter: NotifyStatusFilter::FailedOnly,
        ..cfg.clone()
    };
    assert!(
        evaluate_command_finished(
            &failed_only,
            &make_ev("cargo test", Some(0), 5_000, false, false)
        )
        .is_none()
    );
    let err_nt = evaluate_command_finished(
        &failed_only,
        &make_ev("app.exe", Some(-1_073_741_510), 4_200, false, false),
    )
    .expect("failed command should notify");
    assert!(err_nt.title.contains("0xC000013A"));

    for ignored_cmd in [
        "vim README.md",
        "RUST_LOG=debug sudo -E /usr/bin/nvim src/main.rs",
        "C:\\Tools\\HTOP.EXE",
        "ssh prod-box",
        "tmux attach",
    ] {
        assert!(
            evaluate_command_finished(&cfg, &make_ev(ignored_cmd, Some(0), 60_000, false, false))
                .is_none()
        );
    }
}

#[test]
fn osc_9_99_777_evaluation_enforces_focus_urgency_and_cooldown() {
    fn make_input(
        sid: SessionId,
        tab: TabId,
        pane: PaneId,
        notif: &TerminalNotificationPayload,
        wf: bool,
        pf: bool,
    ) -> TerminalNotificationInput<'_> {
        TerminalNotificationInput {
            session_id: sid,
            window_id: Some(7),
            tab_id: Some(tab),
            pane_id: Some(pane),
            session_title: "zsh",
            window_focused: wf,
            pane_focused: pf,
            seq: 1,
            notification: notif,
        }
    }

    register_test_translations();
    let sid = SessionId::new();
    let tab = TabId::new();
    let pane = PaneId::new();
    let cfg = NotificationsConfig::default();

    let osc9 = TerminalNotificationPayload {
        source: TerminalNotificationSource::Osc9,
        title: None,
        body: "Build complete".to_string(),
        id: None,
        urgency: NotificationUrgency::Normal,
    };
    assert!(
        evaluate_terminal_notification(&cfg, &make_input(sid, tab, pane, &osc9, true, true))
            .is_none()
    );
    let out9 =
        evaluate_terminal_notification(&cfg, &make_input(sid, tab, pane, &osc9, false, true))
            .expect("unfocused OSC 9 should notify");
    assert!(out9.tag.starts_with("pawsh.osc:osc9:"));
    assert_eq!(out9.body, "Build complete");

    let osc99_crit = TerminalNotificationPayload {
        source: TerminalNotificationSource::Osc99,
        title: Some("Deploy Alert".to_string()),
        body: "Disk 98% full".to_string(),
        id: Some("disk-alert-1".to_string()),
        urgency: NotificationUrgency::Critical,
    };
    let crit_out =
        evaluate_terminal_notification(&cfg, &make_input(sid, tab, pane, &osc99_crit, true, true))
            .expect("critical OSC 99 should bypass focus filter");
    assert!(crit_out.title.contains("[Critical]"));
    assert!(crit_out.tag.ends_with(":id:disk-alert-1"));

    let mut st = NotificationsState::default();
    let t0 = Instant::now();
    assert!(st.check_and_record_osc_rate_limit(sid, NotificationUrgency::Normal, t0));
    assert!(!st.check_and_record_osc_rate_limit(
        sid,
        NotificationUrgency::Normal,
        t0 + Duration::from_millis(500),
    ));
    assert!(st.check_and_record_osc_rate_limit(
        sid,
        NotificationUrgency::Critical,
        t0 + Duration::from_millis(300),
    ));
}

#[test]
fn plugin_host_lifecycle_registers_hooks_commands_observer_service_and_translations() {
    let mem = Arc::new(InMemoryCredentialStore::new());
    let vault = NotificationsCredentialVault::with_store(mem as Arc<dyn CredentialStore>);
    let (domain, _ui) = create_plugin_with_vault(vault);
    let mut host = PluginHost::new();
    let id = host.register(domain).unwrap();
    assert_eq!(id.as_str(), PLUGIN_ID);
    assert!(
        host.svg_assets()
            .iter()
            .any(|(path, bytes)| *path == ICON_BELL_ASSET_PATH && !bytes.is_empty())
    );

    host.activate_configured(
        &pawsh_plugin_api::PluginsConfig::default(),
        &PathBuf::from("/tmp"),
    );
    assert!(host.is_active(&id));
    assert!(host.hook_mask().is_active(HookFlags::ON_COMMAND_FINISHED));
    assert!(
        host.hook_mask()
            .is_active(HookFlags::ON_TERMINAL_NOTIFICATION)
    );
    assert!(host.hook_mask().is_active(HookFlags::ON_OUTPUT_BURST));
    assert!(host.commands().get(&CommandId::from(CMD_TOGGLE)).is_some());
    assert!(host.commands().get(&CommandId::from(CMD_TEST)).is_some());
    assert!(
        host.commands()
            .get(&CommandId::from(CMD_OPEN_SETTINGS))
            .is_some()
    );
    assert!(
        host.commands()
            .get(&CommandId::from(CMD_TOGGLE_SILENCE))
            .is_some()
    );
    assert!(
        host.commands()
            .get(&CommandId::from(CMD_TOGGLE_ACTIVITY))
            .is_some()
    );
    // Zero watches armed -> dynamic observer declares EMPTY (zero PTY overhead!).
    assert_eq!(host.output_observers().interest(), ObserverInterest::EMPTY);
    // Decoupled trigger router service is registered.
    assert!(host.services().contains::<NotificationTriggerRouter>());

    assert_eq!(
        host.i18n().t("cmd.notifications.toggle_silence.title"),
        "Toggle Silence Alert for Current Tab"
    );
    host.i18n().set_locale(Locale::ZhCn);
    assert_eq!(
        host.i18n().t("cmd.notifications.toggle_silence.title"),
        "切换当前标签页的静默提醒"
    );

    host.deactivate_plugin(&id).unwrap();
    assert!(host.hook_mask().is_empty());
    assert_eq!(host.commands().all(), []);
    assert!(!host.services().contains::<NotificationTriggerRouter>());
    assert!(host.output_observers().is_empty());
}

struct EmptyView;
impl Render for EmptyView {
    fn render(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        div()
    }
}

#[gpui_kit::test]
fn gpui_end_to_end_dispatch_auto_dismiss_and_activity_silence_lifecycle(cx: &mut TestAppContext) {
    register_test_translations();
    cx.update(|cx| {
        cx.set_app_identity("dev.pawsh.terminal", "Pawsh");
    });

    let mem = Arc::new(InMemoryCredentialStore::new());
    let vault = NotificationsCredentialVault::with_store(mem as Arc<dyn CredentialStore>);
    let (_domain, mut ui) = create_plugin_with_vault(vault);
    let win = cx.open_window(size(px(400.0), px(300.0)), |_, _| EmptyView);
    let tab_id = TabId::new();
    let tab_bg = TabId::new();
    let pane_id = PaneId::new();
    let session_id = SessionId::new();
    let session_bg = SessionId::new();
    let expected_tag = command_notification_tag(77, tab_id, pane_id, 12);

    win.update(cx, |_, window, cx| {
        let _ = ui.on_activate(None, Path::new("/tmp"), window, cx);
        let _ = ui.handle_event(&HostEvent::ActiveTabChanged(tab_id), window, cx);
        let _ = ui.handle_event(
            &HostEvent::CommandFinished {
                window_id: 77,
                tab_id,
                pane_id,
                session_id,
                block_id: 12,
                command: "cargo build --release".to_string(),
                exit_code: Some(0),
                duration_ms: 8_500,
                cwd: Some("/workspace/Pawsh".to_string()),
                session_title: "zsh".to_string(),
                window_focused: false,
                pane_focused: true,
            },
            window,
            cx,
        );
        let _ = ui.handle_event(
            &HostEvent::TerminalNotification {
                session_id,
                pane_id: Some(pane_id),
                tab_id: Some(tab_id),
                window_id: Some(77),
                window_focused: false,
                pane_focused: false,
                notification: TerminalNotificationPayload {
                    source: TerminalNotificationSource::Osc99,
                    title: Some("Tests Finished".to_string()),
                    body: "All 42 specs passed".to_string(),
                    id: Some("spec-run".to_string()),
                    urgency: NotificationUrgency::Normal,
                },
            },
            window,
            cx,
        );

        let _ = ui.handle_event(
            &HostEvent::TabOpened {
                tab_id: tab_bg,
                session_id: session_bg,
            },
            window,
            cx,
        );
        let _ = ui.handle_event(
            &HostEvent::SessionTitleChanged {
                session_id: session_bg,
                title: "prod-deploy".to_string(),
            },
            window,
            cx,
        );
        let _ = ui.handle_message(
            Box::new(NotificationsMessage::ToggleSessionActivityWatch(session_bg)),
            window,
            cx,
        );
        let _ = ui.handle_event(
            &HostEvent::SessionBackgroundActivity {
                session_id: session_bg,
            },
            window,
            cx,
        );
    })
    .unwrap();

    let shown = cx.shown_system_notifications();
    assert_eq!(shown.len(), 3);
    assert_eq!(shown[0].tag.as_ref(), expected_tag);
    assert!(shown[1].tag.as_ref().starts_with("pawsh.osc:osc99:"));
    assert!(shown[2].tag.as_ref().starts_with("pawsh.activity:"));
    assert!(shown[2].title.contains("prod-deploy"));

    win.update(cx, |_, window, cx| {
        let _ = ui.handle_event(&HostEvent::ActiveTabChanged(tab_id), window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let dismissed = cx.dismissed_system_notifications();
    assert_eq!(dismissed.len(), 2);
    assert!(dismissed.contains(&SharedString::from(expected_tag)));
    assert!(dismissed.contains(&shown[1].tag));

    // Hot-disable clears all watches and dismisses remaining notifications cleanly.
    win.update(cx, |_, window, cx| {
        let _ = ui.on_deactivate(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let dismissed_all = cx.dismissed_system_notifications();
    assert_eq!(dismissed_all.len(), 3);
}

#[test]
fn dynamic_observer_tracks_watch_interest_and_trigger_router_records_history() {
    register_test_translations();
    let mem = Arc::new(InMemoryCredentialStore::new());
    let vault = NotificationsCredentialVault::with_store(mem as Arc<dyn CredentialStore>);
    let (domain, mut ui) = create_plugin_pair_with_vault(vault);

    let mut host = PluginHost::new();
    let id = host.register(Box::new(domain)).unwrap();
    host.activate_configured(
        &pawsh_plugin_api::PluginsConfig::default(),
        &PathBuf::from("/tmp"),
    );

    // 1. Zero watches armed => EMPTY observer interest (zero PTY overhead!).
    assert_eq!(host.output_observers().interest(), ObserverInterest::EMPTY);

    let sid = SessionId::new();
    let tab = TabId::new();
    let pane = PaneId::new();
    {
        let mut st = ui.runtime().state.write();
        st.record_session_binding(sid, 1, tab, pane, "staging-api");
    }

    // 2. Arming silence watch flips observer interest to RAW_OUTPUT dynamically.
    let _ = ui.process_message(&NotificationsMessage::ToggleSessionSilenceWatch(sid), None);
    assert_eq!(
        host.output_observers().interest(),
        ObserverInterest::RAW_OUTPUT
    );

    // Raw output chunk resets silence timer cleanly.
    let before = ui.runtime().state.read().alerts.silence_watches[&sid].last_output_at;
    host.output_observers()
        .notify_raw_chunk(&pawsh_plugin_api::TerminalRawChunkEvent {
            session_id: sid,
            is_output: true,
            bytes: b"compiling crate...\n".to_vec(),
            timestamp_ms: 1_000,
        });
    let after = ui.runtime().state.read().alerts.silence_watches[&sid].last_output_at;
    assert!(after >= before);

    // Disarming returns observer interest back to EMPTY.
    let _ = ui.process_message(&NotificationsMessage::ToggleSessionSilenceWatch(sid), None);
    assert_eq!(host.output_observers().interest(), ObserverInterest::EMPTY);

    // 3. Decoupled NotificationTriggerRouter records history & queues OS notification.
    let router = host
        .services()
        .get::<NotificationTriggerRouter>()
        .expect("trigger router registered");
    router.route_trigger_match(TriggerMatchDispatch {
        session_id: sid,
        tab_id: Some(tab),
        pane_id: Some(pane),
        title: "OOM Detected".to_string(),
        body: "Out of memory on worker-3".to_string(),
        session_label: "staging-api".to_string(),
        urgency: NotificationUrgency::Critical,
    });
    let history = ui.history_snapshot();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].kind, NotificationHistoryKind::TriggerMatch);
    assert_eq!(history[0].title, "OOM Detected");
    assert_eq!(ui.runtime().drain_pending_os_notifications().len(), 1);

    host.deactivate_plugin(&id).unwrap();
    assert_eq!(host.output_observers().interest(), ObserverInterest::EMPTY);
}

#[test]
fn tab_switch_syncs_active_session_for_toggle_current_tab_silence_watch() {
    register_test_translations();
    let vault = NotificationsCredentialVault::in_memory();
    let (_domain, mut ui) = create_plugin_pair_with_vault(vault);

    let tab_a = TabId::new();
    let tab_b = TabId::new();
    let pane_a = PaneId::new();
    let pane_b = PaneId::new();
    let sid_a = SessionId::new();
    let sid_b = SessionId::new();

    {
        let mut st = ui.runtime().state.write();
        st.active = true;
        st.record_session_binding(sid_a, 1, tab_a, pane_a, "tab-a");
        st.record_session_binding(sid_b, 1, tab_b, pane_b, "tab-b");
        let _ = st.take_tags_for_tab(tab_a);
        assert_eq!(st.active_session, Some(sid_a));
        // Switching to Tab B must sync active_session to Tab B (not leave stale Tab A).
        let _ = st.take_tags_for_tab(tab_b);
        assert_eq!(st.active_session, Some(sid_b));
    }

    let _ = ui.process_message(&NotificationsMessage::ToggleCurrentTabSilenceWatch, None);
    let st = ui.runtime().state.read();
    assert!(
        st.alerts.is_silence_watched(sid_b),
        "ToggleCurrentTabSilenceWatch must arm the newly focused Tab B session"
    );
    assert!(
        !st.alerts.is_silence_watched(sid_a),
        "ToggleCurrentTabSilenceWatch must not target stale Tab A session"
    );
}

#[test]
fn clear_channel_secret_without_async_runtime_preserves_presence_and_surfaces_error() {
    register_test_translations();
    let vault = NotificationsCredentialVault::in_memory();
    let (_domain, mut ui) = create_plugin_pair_with_vault(vault);
    {
        let mut st = ui.runtime().state.write();
        st.active = true;
        st.keychain_presence
            .set(PushSecretSlot::SlackWebhookUrl, true);
    }

    // Without a bound Tokio runtime, ClearChannelSecret must NOT silently mark the secret deleted.
    let _ = ui.process_message(
        &NotificationsMessage::ClearChannelSecret(PushSecretSlot::SlackWebhookUrl),
        None,
    );
    let st = ui.runtime().state.read();
    assert!(
        st.keychain_presence.has(PushSecretSlot::SlackWebhookUrl),
        "keychain presence must stay intact when async runtime is unavailable"
    );
    let banner = st
        .push_banner
        .as_ref()
        .expect("error banner must surface when clear fails");
    assert!(banner.is_error);
    assert!(banner.message.contains("async runtime unavailable"));
}

#[test]
fn alert_toast_expiry_delay_tracks_live_toasts_and_parks_when_empty() {
    let mut st = NotificationsState::default();
    assert_eq!(st.next_toast_expiry_delay(1_000), None);
    assert!(!st.prune_expired_toasts(1_000));

    st.push_alert_toast(ActiveAlertToast {
        id: 0,
        title: "Silence".to_string(),
        body: "30s elapsed".to_string(),
        kind: AlertToastTone::Warning,
        tab_id: None,
        pane_id: None,
        created_at_ms: 1_000,
        expires_at_ms: 4_500,
    });
    assert_eq!(
        st.next_toast_expiry_delay(2_000),
        Some(Duration::from_millis(2_500))
    );
    assert!(!st.prune_expired_toasts(4_499));
    assert!(st.latest_live_toast(4_499).is_some());

    // Once expired, prune removes it cleanly and next_toast_expiry_delay returns None (zero wakeups).
    assert_eq!(st.next_toast_expiry_delay(4_500), None);
    assert!(st.prune_expired_toasts(4_500));
    assert_eq!(st.active_toasts, Vec::<ActiveAlertToast>::new());
}
