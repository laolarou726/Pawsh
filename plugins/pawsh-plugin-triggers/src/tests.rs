//! Comprehensive unit and integration tests for `pawsh.triggers` (both core trigger actions
//! and Triggers 2.0 RunScript, SendWebhook, HighlightInline, and CaptureOutput actions).

use super::*;
use pawsh_core::{EnvironmentVisualStyle, Locale, SessionId, SessionTarget};
use pawsh_plugin_api::{
    CommandId, KeybindingPlatform, KeybindingsConfig, NotificationUrgency, ObserverInterest,
    PluginHost, PluginsConfig, TerminalInputKind, TerminalLineEvent,
};
use std::path::PathBuf;

#[test]
fn plugin_lifecycle_registers_observer_highlighter_commands_sync_and_deduplicates_dispatch() {
    let (domain, ui) = create_plugin();
    assert_eq!(ui.id().as_str(), PLUGIN_ID);
    assert_eq!(ui.capabilities(), CAPABILITIES);

    let mut host = PluginHost::new();
    let id = host.register(domain).expect("register triggers");

    // Verify EN + zh-CN i18n
    assert_eq!(host.i18n().t("triggers.tab.title"), "Output Triggers");
    host.i18n().set_locale(Locale::ZhCn);
    assert_eq!(host.i18n().t("triggers.tab.title"), "输出触发器");
    host.i18n().set_locale(Locale::En);

    host.activate_configured(&PluginsConfig::default(), &PathBuf::from("/tmp"));
    assert!(host.is_active(&id));
    assert!(host.wants_line_output());
    assert_eq!(host.output_observers().interest(), ObserverInterest::LINE);
    assert_eq!(host.output_observers().len(), 1);
    assert!(host.sync_contributors().get(SYNC_SCOPE_ID).is_some());
    assert!(
        host.services()
            .get::<InlineRowHighlighterService>()
            .is_some(),
        "InlineRowHighlighterService must be registered on activate"
    );

    // Commands & zero shortcut conflicts
    for cmd_id in [
        CMD_OPEN_MANAGER,
        CMD_TOGGLE_ENABLED,
        CMD_TOGGLE_CAPTURED_OUTPUT,
    ] {
        assert!(
            host.commands().get(&CommandId::from(cmd_id)).is_some(),
            "missing command {cmd_id}"
        );
    }
    let overrides = KeybindingsConfig::new();
    for platform in [KeybindingPlatform::MacOs, KeybindingPlatform::Other] {
        let conflicts = host
            .commands()
            .detect_keybinding_conflicts(&overrides, &[], platform);
        assert!(
            conflicts.is_empty(),
            "conflicts on {platform:?}: {conflicts:?}"
        );
    }

    // Dispatching a line via PluginHost::dispatch_line_output must fire ONCE, not twice!
    let sid = SessionId::new();
    let target = SessionTarget::local_default();
    host.dispatch_host_event(&HostEvent::SessionOpened {
        session_id: sid,
        target,
    });
    let ev =
        TerminalLineEvent::new_bounded(sid, None, 1, "[sudo] password for alice:", None, 10_000);
    let actions = host.dispatch_line_output(&ev);
    let notify_flushes = actions
        .iter()
        .filter(|a| matches!(a, HostAction::PluginMessage { plugin_id, .. } if plugin_id.as_str() == PLUGIN_ID))
        .count();
    assert_eq!(
        notify_flushes, 1,
        "line must be evaluated exactly once across observer + ON_LINE_OUTPUT"
    );

    // Disabling triggers via config drops ObserverInterest dynamically to EMPTY.
    let disabled_cfg = TriggersConfig {
        enabled: false,
        rules: Vec::new(),
    };
    host.notify_config_changed(&id, &disabled_cfg.to_toml());
    assert_eq!(host.output_observers().interest(), ObserverInterest::EMPTY);
    assert!(!host.wants_line_output());

    // Deactivate purges everything cleanly (including InlineRowHighlighterService!)
    host.deactivate_plugin(&id).expect("deactivate");
    assert!(!host.is_active(&id));
    assert!(host.output_observers().is_empty());
    assert!(
        host.services()
            .get::<InlineRowHighlighterService>()
            .is_none()
    );
    assert!(host.sync_contributors().get(SYNC_SCOPE_ID).is_none());
    assert!(host.hook_mask().is_empty());
}

#[test]
fn triggers_2_0_actions_script_confirmation_webhook_inline_highlight_and_captured_output() {
    let shared = Arc::new(TriggersSharedState::new());
    shared.activate_with(None);
    shared.apply_config(TriggersConfig {
        enabled: true,
        rules: vec![
            TriggerRule {
                id: "t2.script".to_string(),
                name: "Run Diagnostic".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Regex,
                pattern: r"DIAG (?P<svc>\w+)".to_string(),
                prefilter_keyword: Some("DIAG".to_string()),
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::RunScript {
                    program: "/usr/bin/env".to_string(),
                    args: vec!["--safe".to_string()],
                    working_dir: None,
                    timeout_ms: 5_000,
                },
                guardrails: TriggerGuardrails::for_passive_action(),
                stop_on_match: false,
            },
            TriggerRule {
                id: "t2.webhook".to_string(),
                name: "Deploy Hook".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Keyword,
                pattern: "DEPLOY_DONE".to_string(),
                prefilter_keyword: None,
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::SendWebhook {
                    url: "https://hooks.example.com/pawsh".to_string(),
                    auth_mode: WebhookAuthMode::BearerToken,
                    redact_secrets: true,
                    debounce_ms: 5_000,
                },
                guardrails: TriggerGuardrails::for_passive_action(),
                stop_on_match: false,
            },
            TriggerRule {
                id: "t2.inline".to_string(),
                name: "Inline Warn".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Keyword,
                pattern: "WARN".to_string(),
                prefilter_keyword: None,
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::HighlightInline {
                    preset: InlineHighlightPreset::WarningAmber,
                    fg_hex: None,
                    bg_hex: None,
                    bold: true,
                    italic: false,
                    underline: true,
                },
                guardrails: TriggerGuardrails::for_passive_action(),
                stop_on_match: false,
            },
            TriggerRule {
                id: "t2.capture".to_string(),
                name: "Capture Errors".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Regex,
                pattern: r"ERR\[(\d+)\]".to_string(),
                prefilter_keyword: Some("ERR[".to_string()),
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::CaptureOutput {
                    label_template: "E-$1".to_string(),
                    color_hex: Some("#EF4444".to_string()),
                },
                guardrails: TriggerGuardrails::for_passive_action(),
                stop_on_match: false,
            },
        ],
    });

    // Verify TOML config NEVER persists webhook secrets
    let serialized_toml = shared.read().config.to_toml().to_string();
    assert!(!serialized_toml.contains("secret_value"));
    assert!(serialized_toml.contains("hooks.example.com"));

    let sid = SessionId::new();

    // 1. RunScript queues PendingScriptConfirmation (NEVER executes automatically!) & wakes refresh
    let rev_before_script = shared
        .ui_revision_handle()
        .load(std::sync::atomic::Ordering::Acquire);
    let _ = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        1,
        "DIAG payments; rm -rf /",
        None,
        10_000,
    ));
    assert!(
        shared
            .ui_revision_handle()
            .load(std::sync::atomic::Ordering::Acquire)
            > rev_before_script,
        "queueing RunScript banner must bump ui_revision so idle countdown task wakes"
    );
    assert!(
        shared.next_overlay_timer_delay(10_000).is_some(),
        "pending RunScript banner must arm overlay countdown timer"
    );
    let pending = shared
        .active_pending_script_for(sid, 11_000)
        .expect("script must await explicit user confirmation");
    assert_eq!(pending.program, "/usr/bin/env");
    assert_eq!(pending.args, vec!["--safe"]);
    assert_eq!(
        pending
            .env_vars
            .get("PAWSH_TRIGGER_CAP_SVC")
            .map(String::as_str),
        Some("payments")
    );
    // Cancel clears confirmation cleanly
    let ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));
    ui.process_message(TriggersMessage::CancelPendingScript(pending.request_id));
    assert!(shared.active_pending_script_for(sid, 11_500).is_none());

    // 2. SendWebhook queues redacted payload with real session_id + debounces log flood
    let _ = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        2,
        "DEPLOY_DONE token=ghp_1234567890abcdefghij1234567890",
        None,
        20_000,
    ));
    let _ = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        3,
        "DEPLOY_DONE flood",
        None,
        21_500,
    ));
    let queued = shared.drain_pending_webhooks();
    assert_eq!(
        queued.len(),
        1,
        "second webhook within 5s debounce must be suppressed"
    );
    assert_eq!(queued[0].session_id, sid);
    assert!(!queued[0].payload.line_excerpt.contains("ghp_1234567890"));

    // 3. HighlightInline provides active RowHighlighter spans and clears immediately on deactivate
    assert!(shared.inline_highlighter.is_enabled());
    let mut spans = Vec::new();
    shared
        .inline_highlighter
        .highlight_row("status WARN detected", None, &mut spans);
    assert_eq!(spans.len(), 1);
    assert_eq!((spans[0].start_col, spans[0].end_col), (7, 11));

    // 4. CaptureOutput appends matched line with abs_line jump reference
    let ev_cap =
        TerminalLineEvent::new_bounded(sid, None, 4, "ERR[503] upstream timeout", None, 30_000)
            .with_abs_line(420);
    let _ = shared.evaluate_line_event(&ev_cap);
    {
        let guard = shared.read();
        assert_eq!(guard.captured_output.len(), 1);
        let entry = guard.captured_output.entries.front().unwrap();
        assert_eq!(entry.tag_label, "E-503");
        assert_eq!(entry.jump_abs_line(), 420);
    }

    // Deactivating plugin bumps ui_revision (waking refresh task) & clears overlays immediately
    let rev_before_deact = shared
        .ui_revision_handle()
        .load(std::sync::atomic::Ordering::Acquire);
    shared.deactivate();
    assert!(
        shared
            .ui_revision_handle()
            .load(std::sync::atomic::Ordering::Acquire)
            > rev_before_deact
    );
    assert!(!shared.inline_highlighter.is_enabled());
    assert!(shared.read().captured_output.is_empty());
    assert!(shared.next_overlay_timer_delay(40_000).is_none());
}

#[test]
fn all_five_core_trigger_actions_and_loop_guardrails_work_end_to_end() {
    let shared = Arc::new(TriggersSharedState::new());
    let mut plugin = TriggersPlugin::with_shared(Arc::clone(&shared));
    let ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));
    shared.activate_with(None);

    shared.apply_config(TriggersConfig {
        enabled: true,
        rules: vec![
            TriggerRule {
                id: "act-send".to_string(),
                name: "Expect Confirm".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Regex,
                pattern: r"Confirm (?P<token>[A-Z0-9]+)\?".to_string(),
                prefilter_keyword: Some("Confirm".to_string()),
                case_insensitive: false,
                scope: TriggerScope::Scoped {
                    patterns: vec!["lab-*".to_string()],
                },
                action: TriggerAction::SendText {
                    text: "${token}\\r".to_string(),
                    append_newline: false,
                    mask_in_log: false,
                },
                guardrails: TriggerGuardrails {
                    cooldown_ms: 0,
                    max_per_minute: 10,
                    max_consecutive_auto_sends: 2,
                    fire_once: false,
                },
                stop_on_match: false,
            },
            TriggerRule {
                id: "act-notify".to_string(),
                name: "Build Done".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Regex,
                pattern: r"BUILD (\w+)".to_string(),
                prefilter_keyword: Some("BUILD".to_string()),
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::Notify {
                    title_template: "Build $1".to_string(),
                    body_template: "Line: $0".to_string(),
                    urgency: NotificationUrgency::Critical,
                },
                guardrails: TriggerGuardrails::for_passive_action(),
                stop_on_match: false,
            },
            TriggerRule {
                id: "act-badge".to_string(),
                name: "Alert Badge".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Keyword,
                pattern: "PANIC".to_string(),
                prefilter_keyword: None,
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::HighlightBadge {
                    badge_text: "PANIC".to_string(),
                    color_hex: "#EF4444".to_string(),
                    ttl_ms: 5_000,
                },
                guardrails: TriggerGuardrails::for_passive_action(),
                stop_on_match: false,
            },
            TriggerRule {
                id: "act-env".to_string(),
                name: "Env Switch".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Keyword,
                pattern: "WELCOME TO PRODUCTION".to_string(),
                prefilter_keyword: None,
                case_insensitive: true,
                scope: TriggerScope::Global,
                action: TriggerAction::OverrideEnvPreset {
                    preset_id: "prod".to_string(),
                },
                guardrails: TriggerGuardrails {
                    fire_once: true,
                    ..TriggerGuardrails::for_passive_action()
                },
                stop_on_match: false,
            },
            TriggerRule {
                id: "act-log".to_string(),
                name: "Auto Record".to_string(),
                enabled: true,
                match_mode: TriggerMatchMode::Keyword,
                pattern: "START_DEPLOY".to_string(),
                prefilter_keyword: None,
                case_insensitive: false,
                scope: TriggerScope::Global,
                action: TriggerAction::ToggleSessionLogging {
                    mode: SessionLogActionMode::Start,
                },
                guardrails: TriggerGuardrails::for_passive_action(),
                stop_on_match: false,
            },
        ],
    });

    let sid = SessionId::new();
    let target = SessionTarget::custom(
        "ssh",
        "lab-node-1",
        &serde_json::json!({ "host": "lab-node-1" }),
    )
    .unwrap();
    plugin.on_host_event(&HostEvent::SessionOpened {
        session_id: sid,
        target: target.clone(),
    });

    let a1 = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        1,
        "Confirm ABC123?",
        None,
        1_000,
    ));
    assert!(a1.iter().any(|a| matches!(
        a,
        HostAction::SendSessionInput { session_id, bytes } if *session_id == sid && bytes == b"ABC123\r"
    )));
    let a2 = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        2,
        "Confirm DEF456?",
        None,
        2_000,
    ));
    assert!(a2.iter().any(|a| matches!(
        a,
        HostAction::SendSessionInput { bytes, .. } if bytes == b"DEF456\r"
    )));
    let a3 = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        3,
        "Confirm GHI789?",
        None,
        3_000,
    ));
    assert!(
        !a3.iter()
            .any(|a| matches!(a, HostAction::SendSessionInput { .. })),
        "3rd consecutive auto-send must be blocked by guardrail"
    );
    plugin.on_host_event(&HostEvent::TerminalInputActivity {
        session_id: sid,
        pane_id: pawsh_core::PaneId::new(),
        kind: TerminalInputKind::Text,
    });
    let a4 = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        4,
        "Confirm OK99?",
        None,
        4_000,
    ));
    assert!(a4.iter().any(|a| matches!(
        a,
        HostAction::SendSessionInput { bytes, .. } if bytes == b"OK99\r"
    )));

    let _ = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        5,
        "BUILD FAILED",
        None,
        5_000,
    ));
    let pending = shared.drain_pending_notifications();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].title, "Build FAILED");
    assert_eq!(pending[0].urgency, NotificationUrgency::Critical);

    let _ = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        6,
        "thread panicked: PANIC!",
        None,
        6_000,
    ));
    assert_eq!(shared.active_badge_for(sid, 7_000).unwrap().label, "PANIC");
    assert!(shared.active_badge_for(sid, 12_000).is_none());

    // Manual dismiss clears ONLY the targeted session's active badge immediately.
    let sid_other = SessionId::new();
    let other_target = SessionTarget::local_default();
    shared.register_session(sid_other, &other_target);
    let _ = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid_other,
        None,
        1,
        "thread panicked: PANIC!",
        None,
        6_500,
    ));
    assert!(shared.active_badge_for(sid, 7_000).is_some());
    assert!(shared.active_badge_for(sid_other, 7_000).is_some());
    let _ = ui.process_message(TriggersMessage::DismissBadge(sid));
    assert!(shared.active_badge_for(sid, 7_000).is_none());
    assert!(
        shared.active_badge_for(sid_other, 7_000).is_some(),
        "dismissing one session's highlight badge must not affect sibling sessions"
    );

    let env_actions = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        7,
        "welcome to production cluster",
        None,
        8_000,
    ));
    assert!(
        env_actions
            .iter()
            .any(|a| matches!(a, HostAction::RefreshEnvironment))
    );
    assert_eq!(
        ui.resolve_environment_style_for_session(sid, &target)
            .unwrap()
            .id,
        "prod"
    );

    let log_actions = shared.evaluate_line_event(&TerminalLineEvent::new_bounded(
        sid,
        None,
        8,
        "=== START_DEPLOY ===",
        None,
        9_000,
    ));
    assert!(log_actions.iter().any(|a| matches!(
        a,
        HostAction::InvokeCommand(cmd) if cmd.as_str() == "pawsh.recorder.start"
    )));

    let before_fired = shared.guardrail_status().total_fired;
    let test_hits = shared.test_sample_line("Confirm TEST99?", "lab-node-2");
    assert_eq!(test_hits.len(), 1);
    assert_eq!(test_hits[0].rule_id, "act-send");
    assert_eq!(shared.guardrail_status().total_fired, before_fired);
}

#[test]
fn sync_contributor_roundtrips_trigger_rules() {
    let shared_a = Arc::new(TriggersSharedState::new());
    shared_a.activate_with(None);
    let contrib_a = TriggersSyncContributor::new(Arc::clone(&shared_a));
    assert_eq!(contrib_a.descriptor().scope_id, SYNC_SCOPE_ID);
    let bytes = contrib_a.export_sync_payload().expect("export");

    let shared_b = Arc::new(TriggersSharedState::new());
    shared_b.apply_config(TriggersConfig::empty());
    let contrib_b = TriggersSyncContributor::new(Arc::clone(&shared_b));
    let actions = contrib_b.import_sync_payload(&bytes).expect("import");
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
    );
    assert_eq!(
        shared_b.read().config.rules.len(),
        shared_a.read().config.rules.len()
    );
}

#[test]
fn ui_messages_support_rule_crud_reordering_guardrail_tuning_and_toggle_logging_cmd() {
    assert_eq!(
        SessionLogActionMode::Toggle.recorder_command_id(),
        "pawsh.recorder.toggle_recording"
    );

    let shared = Arc::new(TriggersSharedState::new());
    shared.activate_with(None);
    let ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));

    let initial_len = shared.read().config.rules.len();
    ui.process_message(TriggersMessage::AddRule);
    assert_eq!(shared.read().config.rules.len(), initial_len + 1);
    let added_id = shared.read().config.rules.last().unwrap().id.clone();

    ui.process_message(TriggersMessage::MoveRuleUp(added_id.clone()));
    assert_eq!(shared.read().config.rules[initial_len - 1].id, added_id);

    ui.process_message(TriggersMessage::SetRuleActionKind {
        rule_id: added_id.clone(),
        kind: TriggerActionKind::SendText,
    });
    ui.process_message(TriggersMessage::AdjustMaxConsecutive {
        rule_id: added_id.clone(),
        delta: -100,
    });
    let rule_after = shared
        .read()
        .config
        .rules
        .iter()
        .find(|r| r.id == added_id)
        .unwrap()
        .clone();
    assert_eq!(rule_after.guardrails.max_consecutive_auto_sends, 1);

    ui.process_message(TriggersMessage::ToggleFireOnce(added_id.clone()));
    ui.process_message(TriggersMessage::ToggleRuleEnabled(added_id.clone()));
    ui.process_message(TriggersMessage::DeleteRule(added_id));
    assert_eq!(shared.read().config.rules.len(), initial_len);
}

#[test]
fn smart_prod_banner_avoids_local_false_positives_and_scopes_overrides_per_session() {
    struct PolicyStub {
        enabled: bool,
    }
    impl EnvironmentStylePolicy for PolicyStub {
        fn resolve_override_preset(
            &self,
            preset_id: &str,
            _target: &SessionTarget,
        ) -> Option<EnvironmentVisualStyle> {
            if !self.enabled {
                return None;
            }
            let mut s = resolve_preset_style(preset_id);
            s.watermark_text = None;
            Some(s)
        }
    }

    let shared = Arc::new(TriggersSharedState::new());
    let mut plugin = TriggersPlugin::with_shared(Arc::clone(&shared));
    let ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));
    shared.activate_with(None);

    let local_target = SessionTarget::local_default();
    let local_a = SessionId::new();
    let local_b = SessionId::new();
    plugin.on_host_event(&HostEvent::SessionOpened {
        session_id: local_a,
        target: local_target.clone(),
    });
    plugin.on_host_event(&HostEvent::SessionOpened {
        session_id: local_b,
        target: local_target.clone(),
    });

    for (i, line) in [
        "production",
        "PROD-DB",
        "Creating an optimized production build",
        "WARNING: This is a development server. Do not use it in a production deployment.",
        "*** WARNING: PRODUCTION ENVIRONMENT ***",
    ]
    .iter()
    .enumerate()
    {
        let ev = TerminalLineEvent::new_bounded(
            local_a,
            None,
            i as u64 + 1,
            line,
            None,
            1_000 + i as u64,
        );
        let actions = shared.evaluate_line_event(&ev);
        assert!(
            !actions
                .iter()
                .any(|a| matches!(a, HostAction::RefreshEnvironment)),
            "local line `{line}` must not trigger prod isolation"
        );
        assert!(
            ui.resolve_environment_style_for_session(local_a, &local_target)
                .is_none()
        );
    }

    let ssh_target =
        SessionTarget::custom("ssh", "app-01", &serde_json::json!({ "host": "10.0.0.9" })).unwrap();
    let ssh_a = SessionId::new();
    let ssh_b = SessionId::new();
    plugin.on_host_event(&HostEvent::SessionOpened {
        session_id: ssh_a,
        target: ssh_target.clone(),
    });
    plugin.on_host_event(&HostEvent::SessionOpened {
        session_id: ssh_b,
        target: ssh_target,
    });

    let mut alt_ev = TerminalLineEvent::new_bounded(
        ssh_a,
        None,
        10,
        "*** WARNING: PRODUCTION ENVIRONMENT ***",
        None,
        3_000,
    );
    alt_ev.in_alt_screen = true;
    assert!(
        !shared
            .evaluate_line_event(&alt_ev)
            .iter()
            .any(|a| matches!(a, HostAction::RefreshEnvironment))
    );

    plugin.on_host_event(&HostEvent::SessionRunningCommandChanged {
        session_id: local_a,
        command: Some("ssh 10.99.0.10".to_string()),
    });
    let ev_nested =
        TerminalLineEvent::new_bounded(local_a, None, 50, "WELCOME TO PROD-CLUSTER", None, 5_000);
    assert!(
        shared
            .evaluate_line_event(&ev_nested)
            .iter()
            .any(|a| matches!(a, HostAction::RefreshEnvironment))
    );
    assert_eq!(
        ui.resolve_environment_style_for_session(local_a, &local_target)
            .map(|s| s.id),
        Some("prod".to_string())
    );
    assert!(
        ui.resolve_environment_style_for_session(local_b, &local_target)
            .is_none()
    );

    let revert = plugin.on_host_event(&HostEvent::SessionRunningCommandChanged {
        session_id: local_a,
        command: None,
    });
    assert!(
        revert
            .iter()
            .any(|a| matches!(a, HostAction::RefreshEnvironment))
    );
    assert!(
        ui.resolve_environment_style_for_session(local_a, &local_target)
            .is_none()
    );

    shared.set_env_policy(Some(Arc::new(PolicyStub { enabled: true })));
    plugin.on_host_event(&HostEvent::SessionRunningCommandChanged {
        session_id: local_a,
        command: Some("ssh 10.99.0.10".to_string()),
    });
    let ev_nested_2 = TerminalLineEvent::new_bounded(
        local_a,
        None,
        51,
        "*** WARNING: PRODUCTION ENVIRONMENT ***",
        None,
        12_000,
    );
    assert!(
        shared
            .evaluate_line_event(&ev_nested_2)
            .iter()
            .any(|a| matches!(a, HostAction::RefreshEnvironment))
    );
    assert!(
        ui.resolve_environment_style_for_session(local_a, &local_target)
            .unwrap()
            .watermark_text
            .is_none()
    );
    shared.set_env_policy(Some(Arc::new(PolicyStub { enabled: false })));
    assert!(
        ui.resolve_environment_style_for_session(local_a, &local_target)
            .is_none()
    );
    let _ = ssh_b;
}

#[test]
fn set_field_text_updates_script_program_and_persists_rule() {
    use crate::engine::{TriggerAction, TriggerActionKind};
    use crate::state::{TriggerEditField, TriggersMessage};

    let shared = Arc::new(TriggersSharedState::new());
    let ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));

    // Create a new rule and switch its action to RunScript
    let _ = ui.process_message(TriggersMessage::AddRule);
    let rule_id = shared
        .read()
        .expanded_rule_id
        .clone()
        .expect("newly created rule is expanded");
    let _ = ui.process_message(TriggersMessage::SetRuleActionKind {
        rule_id: rule_id.clone(),
        kind: TriggerActionKind::RunScript,
    });

    // Picking a script executable via Browse updates editor, syncs rule, and saves plugin config
    let actions = ui.process_message(TriggersMessage::SetFieldText {
        field: TriggerEditField::ScriptProgram,
        text: "/usr/local/bin/notify-oncall.sh".to_string(),
    });
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::SavePluginConfig { .. })),
        "setting ScriptProgram must persist updated trigger config"
    );

    let guard = shared.read();
    assert_eq!(guard.focused_field, Some(TriggerEditField::ScriptProgram));
    let rule = guard
        .config
        .rules
        .iter()
        .find(|r| r.id == rule_id)
        .expect("rule present");
    match &rule.action {
        TriggerAction::RunScript { program, .. } => {
            assert_eq!(program, "/usr/local/bin/notify-oncall.sh");
        }
        other => panic!("expected RunScript action, got {other:?}"),
    }
}

#[test]
fn active_pane_and_tab_changes_blur_captured_output_search_focus() {
    use pawsh_ui::UiPlugin as _;

    let shared = Arc::new(TriggersSharedState::default());
    let ui = TriggersUiPlugin::with_shared(Arc::clone(&shared));
    assert!(
        ui.subscribed_events()
            .contains(HookFlags::ON_ACTIVE_PANE_CHANGED | HookFlags::ON_ACTIVE_TAB_CHANGED)
    );

    shared.write().captured_output.search_focused = true;
    let actions = ui.process_host_event(&HostEvent::ActivePaneChanged(pawsh_core::PaneId::new()));
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );
    assert!(!shared.read().captured_output.search_focused);

    shared.write().captured_output.search_focused = true;
    let actions = ui.process_host_event(&HostEvent::ActiveTabChanged(pawsh_core::TabId::new()));
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, HostAction::NotifyPluginUi))
    );
    assert!(!shared.read().captured_output.search_focused);
}
